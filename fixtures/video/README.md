# Video fixture

`clip-2s.mp4`: two seconds of a test pattern (H.264, 160x120) with a 440 Hz
tone (AAC mono). Generated, no third-party content:

```
ffmpeg -f lavfi -i testsrc=size=160x120:rate=10:duration=2 \
       -f lavfi -i sine=frequency=440:duration=2 \
       -c:v libx264 -preset veryslow -crf 40 -pix_fmt yuv420p \
       -c:a aac -b:a 48k -ac 1 -movflags +faststart -map_metadata -1 clip-2s.mp4
```

Used to check that converting a video keeps the sound and drops the picture
(`crates/fincast-audio/tests/transcode.rs`, `scripts/smoke-test.sh`).
