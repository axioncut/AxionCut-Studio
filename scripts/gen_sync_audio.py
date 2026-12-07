"""Generate deterministic broadband non-periodic chirp WAV fixtures for GCC-PHAT sync tests."""
from pathlib import Path
import math
import struct
import sys
import wave


def write_wav_pcm16(path: Path, samples: list[float], sample_rate: int = 48000) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with wave.open(str(path), "wb") as wf:
        wf.setnchannels(1)
        wf.setsampwidth(2)
        wf.setframerate(sample_rate)
        packed = bytearray(len(samples) * 2)
        for i, s in enumerate(samples):
            v = max(-1.0, min(1.0, s))
            struct.pack_into("<h", packed, i * 2, int(v * 32767.0))
        wf.writeframes(packed)


def synth_signal(t: float) -> float:
    # Active speech-like bursts only between 2.0s and 13.5s (2s leading silence tests VAD!)
    if t < 2.0 or t > 13.5:
        return 0.0
    # Non-periodic prime-spaced broadband chirps (razor-sharp GCC-PHAT peak)
    m1 = t % 1.73
    m2 = (t + 0.61) % 2.29
    m3 = (t + 0.19) % 3.11
    val = 0.0
    if m1 < 0.14:
        val += 0.45 * math.sin(2.0 * math.pi * (320.0 + 1900.0 * m1) * t)
    if m2 < 0.18:
        val += 0.35 * math.sin(2.0 * math.pi * (480.0 + 1100.0 * m2) * t)
    if m3 < 0.11:
        val += 0.25 * math.sin(2.0 * math.pi * (900.0 + 2400.0 * m3) * t)
    return val


def main() -> None:
    out_dir = Path(sys.argv[1])
    sr = 48000
    duration_sec = 15.0
    n = int(sr * duration_sec)

    # Camera reference audio
    cam = [synth_signal(i / sr) for i in range(n)]
    write_wav_pcm16(out_dir / "_sync_cam_tmp.wav", cam, sr)

    # External mic audio: delayed by +1.370s AND drifted by +50 ppm
    # i.e. at mic time t_mic, the corresponding camera event happened at (t_mic - 1.370) / (1 + 50e-6)
    delay_sec = 1.370
    drift = 1.0 + 50e-6
    n_mic = int(sr * (duration_sec + delay_sec + 0.5))
    mic = [synth_signal((i / sr - delay_sec) / drift) for i in range(n_mic)]
    write_wav_pcm16(out_dir / "sync_ext_mic.wav", mic, sr)
    print(f"Generated sync WAV pair in {out_dir} (delay=+{delay_sec}s, drift=+50ppm)")


if __name__ == "__main__":
    main()
