# Test data

Every file here is a synthetic sine tone made with FFmpeg's `sine` source and encoded with
FFmpeg (`Lavf`), for the decoder and stream tests. They contain no third-party recordings,
music or speech, so no one else's rights are involved; they are part of this repository and
under its licence (MIT).

| File | Content |
| --- | --- |
| `sine_44k.mp3`, `sine_44k.flac`, `sine_44k.m4a` | 1 s sine, 44.1 kHz stereo |
| `sine_32k_mono.ogg` | 1 s sine, 32 kHz mono, Ogg Vorbis |
| `stream-1khz.aac` | 3 s sine of 1 kHz, 32 kHz mono, ADTS AAC (stream tests) |

Example to make a new one: `ffmpeg -f lavfi -i "sine=frequency=1000:duration=3:sample_rate=32000" -ac 1 -c:a aac -f adts stream-1khz.aac`
