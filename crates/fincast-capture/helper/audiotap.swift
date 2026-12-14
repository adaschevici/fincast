// fincast-audiotap: hands fincast a copy of the sound one program plays.
//
// Usage: fincast-audiotap --root-pid PID [--listen]
//        fincast-audiotap --check
//
// It listens to the process PID and every process started by it (a browser
// plays sound from a child process), using Core Audio process taps, which
// exist since macOS 14.2. Only that program's sound is copied: not the
// microphone, not other programs. Nothing is attached to the program and
// nothing is sent to it.
//
// The sound goes to standard output as framed messages (one type byte, the
// payload length as a little-endian UInt32, the payload):
//
//   F  JSON {"sample_rate":48000,"channels":2}, before the first audio
//   A  audio: interleaved 32-bit float samples
//   I  a line of text for the log
//   E  a line of text saying why this program gives up
//   X  empty: the program being recorded has quit
//
// It stops when its standard input closes, or when the program it listens
// to has quit.
//
// While it is recorded the program is muted on the speakers; --listen leaves
// it audible.
//
// The Core Audio calls follow Apple's "Capturing system audio with Core
// Audio taps" and the open-source projects AudioCap (insidegui) and
// audiotee (makeusabrew).

import AudioToolbox
import CoreAudio
import Foundation

// MARK: - Messages

let writer = DispatchQueue(label: "org.fincast.audiotap.writer")
let output = FileHandle.standardOutput

func frame(_ kind: Character, _ payload: Data) -> Data {
    var data = Data(capacity: payload.count + 5)
    data.append(kind.asciiValue ?? 0x3F)
    let length = UInt32(payload.count)
    data.append(UInt8(truncatingIfNeeded: length))
    data.append(UInt8(truncatingIfNeeded: length >> 8))
    data.append(UInt8(truncatingIfNeeded: length >> 16))
    data.append(UInt8(truncatingIfNeeded: length >> 24))
    data.append(payload)
    return data
}

/// Queues a message. If fincast is gone there is nobody to record for.
func emit(_ kind: Character, _ payload: Data) {
    let data = frame(kind, payload)
    writer.async {
        do {
            try output.write(contentsOf: data)
        } catch {
            exit(0)
        }
    }
}

func info(_ text: String) {
    emit("I", Data(text.utf8))
}

/// Writes what is queued, then ends the program.
func finish(_ code: Int32) -> Never {
    writer.sync {}
    exit(code)
}

func giveUp(_ text: String) -> Never {
    emit("E", Data(text.utf8))
    finish(1)
}

// MARK: - Core Audio helpers

struct Failure: Error, CustomStringConvertible {
    let description: String
    init(_ description: String) {
        self.description = description
    }
}

let systemObject = AudioObjectID(kAudioObjectSystemObject)

func globalAddress(_ selector: AudioObjectPropertySelector) -> AudioObjectPropertyAddress {
    return AudioObjectPropertyAddress(
        mSelector: selector,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain)
}

/// Every program that has registered with the sound system.
func audioProcessObjects() -> [AudioObjectID] {
    var address = globalAddress(kAudioHardwarePropertyProcessObjectList)
    var size: UInt32 = 0
    guard AudioObjectGetPropertyDataSize(systemObject, &address, 0, nil, &size) == noErr else {
        return []
    }
    let count = Int(size) / MemoryLayout<AudioObjectID>.size
    guard count > 0 else {
        return []
    }
    var objects = [AudioObjectID](repeating: AudioObjectID(kAudioObjectUnknown), count: count)
    let status = AudioObjectGetPropertyData(systemObject, &address, 0, nil, &size, &objects)
    guard status == noErr else {
        return []
    }
    return Array(objects.prefix(Int(size) / MemoryLayout<AudioObjectID>.size))
}

/// The process id behind a sound system process object.
func processID(of object: AudioObjectID) -> pid_t? {
    var address = globalAddress(kAudioProcessPropertyPID)
    var pid: pid_t = -1
    var size = UInt32(MemoryLayout<pid_t>.size)
    let status = AudioObjectGetPropertyData(object, &address, 0, nil, &size, &pid)
    guard status == noErr, pid > 0 else {
        return nil
    }
    return pid
}

/// Each running process and its parent, from `ps`.
func parentTable() -> [pid_t: pid_t] {
    let ps = Process()
    ps.executableURL = URL(fileURLWithPath: "/bin/ps")
    ps.arguments = ["-axo", "pid=,ppid="]
    let pipe = Pipe()
    ps.standardInput = FileHandle.nullDevice
    ps.standardOutput = pipe
    ps.standardError = FileHandle.nullDevice
    do {
        try ps.run()
    } catch {
        return [:]
    }
    let data = pipe.fileHandleForReading.readDataToEndOfFile()
    ps.waitUntilExit()
    var table: [pid_t: pid_t] = [:]
    let text = String(decoding: data, as: UTF8.self)
    for line in text.split(separator: "\n") {
        let fields = line.split(separator: " ", omittingEmptySubsequences: true)
        if fields.count == 2, let pid = pid_t(fields[0]), let parent = pid_t(fields[1]) {
            table[pid] = parent
        }
    }
    return table
}

/// `root` and everything started by it, directly or indirectly.
func family(of root: pid_t) -> Set<pid_t> {
    let table = parentTable()
    var members: Set<pid_t> = [root]
    var grew = true
    while grew {
        grew = false
        for (pid, parent) in table where members.contains(parent) && !members.contains(pid) {
            members.insert(pid)
            grew = true
        }
    }
    return members
}

func isRunning(_ pid: pid_t) -> Bool {
    if kill(pid, 0) == 0 {
        return true
    }
    // EPERM: it exists but belongs to someone else.
    return errno == EPERM
}

// MARK: - The tap

/// One tap on a fixed set of processes, with the device that reads it.
final class Capture {
    private let audible: Bool
    private let queue = DispatchQueue(label: "org.fincast.audiotap.audio", qos: .userInitiated)
    private var tapID = AudioObjectID(kAudioObjectUnknown)
    private var deviceID = AudioObjectID(kAudioObjectUnknown)
    private var procID: AudioDeviceIOProcID?
    private var sampleRate: Double = 0
    /// What was last announced with an F message. Only touched on `queue`.
    private var announcedRate = 0
    private var announcedChannels = 0
    /// The processes the tap listens to.
    private(set) var tapped: [AudioObjectID] = []

    init(audible: Bool) {
        self.audible = audible
    }

    func start(_ objects: [AudioObjectID]) throws {
        let description = CATapDescription(stereoMixdownOfProcesses: objects)
        description.uuid = UUID()
        description.name = "fincast recording"
        description.isPrivate = true
        description.muteBehavior = audible ? .unmuted : .mutedWhenTapped

        var tap = AudioObjectID(kAudioObjectUnknown)
        var status = AudioHardwareCreateProcessTap(description, &tap)
        guard status == noErr, tap != AudioObjectID(kAudioObjectUnknown) else {
            throw Failure("macOS did not create the recording tap (error \(status))")
        }
        tapID = tap

        var formatAddress = globalAddress(kAudioTapPropertyFormat)
        var format = AudioStreamBasicDescription()
        var formatSize = UInt32(MemoryLayout<AudioStreamBasicDescription>.size)
        status = AudioObjectGetPropertyData(tap, &formatAddress, 0, nil, &formatSize, &format)
        guard status == noErr else {
            stop()
            throw Failure("macOS did not say what format the tap delivers (error \(status))")
        }
        let isFloat = format.mFormatFlags & kAudioFormatFlagIsFloat != 0
        guard format.mFormatID == kAudioFormatLinearPCM, isFloat, format.mBitsPerChannel == 32,
            format.mSampleRate > 0
        else {
            stop()
            throw Failure(
                "the tap delivers a format this recorder does not know (id \(format.mFormatID), "
                    + "flags \(format.mFormatFlags), \(format.mBitsPerChannel) bits)")
        }
        sampleRate = format.mSampleRate

        // The tap's own name in the sound system.
        var uidAddress = globalAddress(kAudioTapPropertyUID)
        var uid: CFString = description.uuid.uuidString as CFString
        var uidSize = UInt32(MemoryLayout<CFString>.stride)
        status = withUnsafeMutablePointer(to: &uid) { pointer in
            AudioObjectGetPropertyData(tap, &uidAddress, 0, nil, &uidSize, pointer)
        }
        guard status == noErr else {
            stop()
            throw Failure("macOS did not name the recording tap (error \(status))")
        }

        // A private device with no hardware in it; the tap becomes its only input.
        let device: [String: Any] = [
            kAudioAggregateDeviceNameKey: "fincast recording",
            kAudioAggregateDeviceUIDKey: UUID().uuidString,
            kAudioAggregateDeviceSubDeviceListKey: [] as CFArray,
            kAudioAggregateDeviceIsPrivateKey: true,
            kAudioAggregateDeviceIsStackedKey: false,
            kAudioAggregateDeviceTapAutoStartKey: true,
        ]
        var aggregate = AudioObjectID(kAudioObjectUnknown)
        status = AudioHardwareCreateAggregateDevice(device as CFDictionary, &aggregate)
        guard status == noErr, aggregate != AudioObjectID(kAudioObjectUnknown) else {
            stop()
            throw Failure("macOS did not create the recording device (error \(status))")
        }
        deviceID = aggregate

        var tapListAddress = globalAddress(kAudioAggregateDevicePropertyTapList)
        let tapList = [uid] as CFArray
        let tapListSize = UInt32(MemoryLayout<CFArray>.stride)
        status = withUnsafePointer(to: tapList) { pointer in
            AudioObjectSetPropertyData(aggregate, &tapListAddress, 0, nil, tapListSize, pointer)
        }
        guard status == noErr else {
            stop()
            throw Failure("macOS did not connect the tap to the recording device (error \(status))")
        }

        var proc: AudioDeviceIOProcID?
        status = AudioDeviceCreateIOProcIDWithBlock(&proc, aggregate, queue) {
            [weak self] _, input, _, _, _ in
            self?.receive(input)
        }
        guard status == noErr, proc != nil else {
            stop()
            throw Failure("macOS did not accept the recording callback (error \(status))")
        }
        procID = proc

        status = AudioDeviceStart(aggregate, proc)
        guard status == noErr else {
            stop()
            throw Failure("macOS did not start the recording device (error \(status))")
        }
        tapped = objects
    }

    func stop() {
        if deviceID != AudioObjectID(kAudioObjectUnknown) {
            if let proc = procID {
                AudioDeviceStop(deviceID, proc)
                AudioDeviceDestroyIOProcID(deviceID, proc)
            }
            AudioHardwareDestroyAggregateDevice(deviceID)
        }
        if tapID != AudioObjectID(kAudioObjectUnknown) {
            AudioHardwareDestroyProcessTap(tapID)
        }
        procID = nil
        deviceID = AudioObjectID(kAudioObjectUnknown)
        tapID = AudioObjectID(kAudioObjectUnknown)
        tapped = []
        // Let callbacks that are already running finish before anything new starts.
        queue.sync {}
    }

    /// Called by Core Audio with the next piece of sound.
    private func receive(_ input: UnsafePointer<AudioBufferList>) {
        let buffers = UnsafeMutableAudioBufferListPointer(UnsafeMutablePointer(mutating: input))
        guard buffers.count > 0 else {
            return
        }
        let first = buffers[0]
        guard let firstData = first.mData, first.mDataByteSize > 0 else {
            return
        }
        let sampleSize = MemoryLayout<Float32>.size
        var channels = Int(first.mNumberChannels)
        var payload: Data
        var onePerChannel = buffers.count > 1
        if onePerChannel {
            for buffer in buffers where buffer.mNumberChannels != 1 {
                onePerChannel = false
            }
        }
        if onePerChannel {
            // One buffer per channel: weave them into frames.
            channels = buffers.count
            let frames = Int(first.mDataByteSize) / sampleSize
            var samples = [Float32](repeating: 0, count: frames * channels)
            for channel in 0..<channels {
                let buffer = buffers[channel]
                guard let data = buffer.mData else {
                    continue
                }
                let source = data.assumingMemoryBound(to: Float32.self)
                let available = min(frames, Int(buffer.mDataByteSize) / sampleSize)
                for index in 0..<available {
                    samples[index * channels + channel] = source[index]
                }
            }
            payload = samples.withUnsafeBufferPointer { Data(buffer: $0) }
        } else {
            // Already in frames.
            payload = Data(bytes: firstData, count: Int(first.mDataByteSize))
        }
        guard channels > 0 else {
            return
        }
        let rate = Int(sampleRate.rounded())
        if announcedRate != rate || announcedChannels != channels {
            announcedRate = rate
            announcedChannels = channels
            let json = "{\"sample_rate\":\(rate),\"channels\":\(channels)}"
            emit("F", Data(json.utf8))
        }
        emit("A", payload)
    }
}

// MARK: - Following the program

final class Follower {
    private let root: pid_t
    private let capture: Capture
    private let queue = DispatchQueue(label: "org.fincast.audiotap.control")
    private var timer: DispatchSourceTimer?
    private var seen: [AudioObjectID]?
    private var waitingSaid = false

    init(root: pid_t, audible: Bool) {
        self.root = root
        self.capture = Capture(audible: audible)
    }

    func run() {
        // Look again whenever a program starts or stops using sound...
        var address = globalAddress(kAudioHardwarePropertyProcessObjectList)
        let status = AudioObjectAddPropertyListenerBlock(systemObject, &address, queue) {
            [weak self] _, _ in
            self?.refresh()
        }
        if status != noErr {
            info("could not watch the list of programs that play sound (error \(status))")
        }
        // ...and once a second, which also notices when the program quits.
        let timer = DispatchSource.makeTimerSource(queue: queue)
        timer.schedule(deadline: .now(), repeating: .seconds(1))
        timer.setEventHandler { [weak self] in
            self?.refresh()
        }
        self.timer = timer
        timer.resume()
    }

    func shutDown(_ code: Int32) -> Never {
        capture.stop()
        finish(code)
    }

    /// Stops from another thread, after the work in progress.
    func stopFromOutside() -> Never {
        queue.sync {
            capture.stop()
        }
        finish(0)
    }

    private func refresh() {
        guard isRunning(root) else {
            capture.stop()
            emit("X", Data())
            finish(0)
        }
        let objects = audioProcessObjects().sorted()
        if let seen = seen, seen == objects {
            return
        }
        seen = objects
        let members = family(of: root)
        let wanted = objects.filter { object in
            guard let pid = processID(of: object) else {
                return false
            }
            return members.contains(pid)
        }
        if wanted == capture.tapped {
            if wanted.isEmpty && !waitingSaid {
                waitingSaid = true
                info("waiting: the program has not opened a sound output yet")
            }
            return
        }
        capture.stop()
        if wanted.isEmpty {
            info("the program closed its sound output")
            return
        }
        do {
            try capture.start(wanted)
            info("listening to \(wanted.count) process(es) of the program")
        } catch {
            capture.stop()
            giveUp("\(error)")
        }
    }
}

// MARK: - Start

@main
enum AudioTap {
    static func main() {
        signal(SIGPIPE, SIG_IGN)

        var rootPID: pid_t?
        var audible = false
        var arguments = Array(CommandLine.arguments.dropFirst())
        while !arguments.isEmpty {
            let argument = arguments.removeFirst()
            switch argument {
            case "--check":
                let version = ProcessInfo.processInfo.operatingSystemVersion
                print("\(version.majorVersion).\(version.minorVersion).\(version.patchVersion)")
                exit(0)
            case "--listen":
                audible = true
            case "--root-pid":
                if !arguments.isEmpty {
                    rootPID = pid_t(arguments.removeFirst())
                }
            default:
                FileHandle.standardError.write(Data("unknown argument \(argument)\n".utf8))
                exit(2)
            }
        }

        guard let root = rootPID, root > 0 else {
            FileHandle.standardError.write(
                Data("usage: fincast-audiotap --root-pid PID [--listen] | --check\n".utf8))
            exit(2)
        }

        let follower = Follower(root: root, audible: audible)
        follower.run()

        // fincast closes this program's input when the recording is over.
        let inputWatcher = Thread {
            let input = FileHandle.standardInput
            while true {
                let data = input.availableData
                if data.isEmpty {
                    break
                }
            }
            follower.stopFromOutside()
        }
        inputWatcher.start()

        dispatchMain()
    }
}
