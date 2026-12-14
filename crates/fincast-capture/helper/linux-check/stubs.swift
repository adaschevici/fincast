// Stand-ins for the Apple declarations the helper uses, with the signatures
// Apple's SDK gives them in Swift. Only for type checking on Linux.
import Foundation

typealias AudioObjectID = UInt32
typealias OSStatus = Int32
typealias AudioObjectPropertySelector = UInt32
typealias AudioObjectPropertyScope = UInt32
typealias AudioObjectPropertyElement = UInt32
typealias AudioFormatID = UInt32
typealias AudioFormatFlags = UInt32
typealias CFString = NSString
typealias CFArray = NSArray
typealias CFDictionary = NSDictionary

let noErr: OSStatus = 0
let kAudioObjectSystemObject: Int32 = 1
let kAudioObjectUnknown: AudioObjectID = 0
let kAudioObjectPropertyScopeGlobal: AudioObjectPropertyScope = 1
let kAudioObjectPropertyElementMain: AudioObjectPropertyElement = 0
let kAudioHardwarePropertyProcessObjectList: AudioObjectPropertySelector = 1
let kAudioProcessPropertyPID: AudioObjectPropertySelector = 2
let kAudioTapPropertyFormat: AudioObjectPropertySelector = 3
let kAudioTapPropertyUID: AudioObjectPropertySelector = 4
let kAudioAggregateDevicePropertyTapList: AudioObjectPropertySelector = 5
let kAudioFormatLinearPCM: AudioFormatID = 1
let kAudioFormatFlagIsFloat: AudioFormatFlags = 1
let kAudioAggregateDeviceNameKey = "name"
let kAudioAggregateDeviceUIDKey = "uid"
let kAudioAggregateDeviceSubDeviceListKey = "subdevices"
let kAudioAggregateDeviceIsPrivateKey = "private"
let kAudioAggregateDeviceIsStackedKey = "stacked"
let kAudioAggregateDeviceTapAutoStartKey = "tapautostart"

struct AudioObjectPropertyAddress {
    var mSelector: AudioObjectPropertySelector
    var mScope: AudioObjectPropertyScope
    var mElement: AudioObjectPropertyElement
    init(mSelector: AudioObjectPropertySelector, mScope: AudioObjectPropertyScope, mElement: AudioObjectPropertyElement) {
        self.mSelector = mSelector; self.mScope = mScope; self.mElement = mElement
    }
}
struct AudioStreamBasicDescription {
    var mSampleRate: Float64 = 0
    var mFormatID: AudioFormatID = 0
    var mFormatFlags: AudioFormatFlags = 0
    var mBytesPerPacket: UInt32 = 0
    var mFramesPerPacket: UInt32 = 0
    var mBytesPerFrame: UInt32 = 0
    var mChannelsPerFrame: UInt32 = 0
    var mBitsPerChannel: UInt32 = 0
    var mReserved: UInt32 = 0
    init() {}
}
struct AudioTimeStamp {}
struct AudioBuffer {
    var mNumberChannels: UInt32
    var mDataByteSize: UInt32
    var mData: UnsafeMutableRawPointer?
}
struct AudioBufferList {
    var mNumberBuffers: UInt32
    var mBuffers: (AudioBuffer)
}
struct UnsafeMutableAudioBufferListPointer: MutableCollection, RandomAccessCollection {
    init(_ p: UnsafeMutablePointer<AudioBufferList>) {}
    init?(_ p: UnsafeMutablePointer<AudioBufferList>?) { return nil }
    var startIndex: Int { 0 }
    var endIndex: Int { 0 }
    subscript(index: Int) -> AudioBuffer {
        get { fatalError() }
        nonmutating set {}
    }
}
enum CATapMuteBehavior { case unmuted, muted, mutedWhenTapped }
class CATapDescription {
    init(stereoMixdownOfProcesses processes: [AudioObjectID]) {}
    var uuid = UUID()
    var name = ""
    var isPrivate = false
    var muteBehavior = CATapMuteBehavior.unmuted
}
typealias AudioDeviceIOProcID = @convention(c) (AudioObjectID) -> OSStatus
typealias AudioDeviceIOBlock = (UnsafePointer<AudioTimeStamp>, UnsafePointer<AudioBufferList>, UnsafePointer<AudioTimeStamp>, UnsafeMutablePointer<AudioBufferList>, UnsafePointer<AudioTimeStamp>) -> Void
typealias AudioObjectPropertyListenerBlock = (UInt32, UnsafePointer<AudioObjectPropertyAddress>) -> Void

@discardableResult func AudioObjectGetPropertyDataSize(_ inObjectID: AudioObjectID, _ inAddress: UnsafePointer<AudioObjectPropertyAddress>, _ inQualifierDataSize: UInt32, _ inQualifierData: UnsafeRawPointer?, _ outDataSize: UnsafeMutablePointer<UInt32>) -> OSStatus { 0 }
@discardableResult func AudioObjectGetPropertyData(_ inObjectID: AudioObjectID, _ inAddress: UnsafePointer<AudioObjectPropertyAddress>, _ inQualifierDataSize: UInt32, _ inQualifierData: UnsafeRawPointer?, _ ioDataSize: UnsafeMutablePointer<UInt32>, _ outData: UnsafeMutableRawPointer) -> OSStatus { 0 }
@discardableResult func AudioObjectSetPropertyData(_ inObjectID: AudioObjectID, _ inAddress: UnsafePointer<AudioObjectPropertyAddress>, _ inQualifierDataSize: UInt32, _ inQualifierData: UnsafeRawPointer?, _ inDataSize: UInt32, _ inData: UnsafeRawPointer) -> OSStatus { 0 }
@discardableResult func AudioHardwareCreateProcessTap(_ inDescription: CATapDescription!, _ outTapID: UnsafeMutablePointer<AudioObjectID>!) -> OSStatus { 0 }
@discardableResult func AudioHardwareDestroyProcessTap(_ inTapID: AudioObjectID) -> OSStatus { 0 }
@discardableResult func AudioHardwareCreateAggregateDevice(_ inDescription: CFDictionary, _ outDeviceID: UnsafeMutablePointer<AudioObjectID>) -> OSStatus { 0 }
@discardableResult func AudioHardwareDestroyAggregateDevice(_ inDeviceID: AudioObjectID) -> OSStatus { 0 }
@discardableResult func AudioDeviceCreateIOProcIDWithBlock(_ outIOProcID: UnsafeMutablePointer<AudioDeviceIOProcID?>, _ inDevice: AudioObjectID, _ inDispatchQueue: DispatchQueue?, _ inIOBlock: @escaping AudioDeviceIOBlock) -> OSStatus { 0 }
@discardableResult func AudioDeviceStart(_ inDevice: AudioObjectID, _ inProcID: AudioDeviceIOProcID?) -> OSStatus { 0 }
@discardableResult func AudioDeviceStop(_ inDevice: AudioObjectID, _ inProcID: AudioDeviceIOProcID?) -> OSStatus { 0 }
@discardableResult func AudioDeviceDestroyIOProcID(_ inDevice: AudioObjectID, _ inIOProcID: @escaping AudioDeviceIOProcID) -> OSStatus { 0 }
@discardableResult func AudioObjectAddPropertyListenerBlock(_ inObjectID: AudioObjectID, _ inAddress: UnsafePointer<AudioObjectPropertyAddress>, _ inDispatchQueue: DispatchQueue?, _ inBlock: @escaping AudioObjectPropertyListenerBlock) -> OSStatus { 0 }
