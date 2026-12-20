# SPDX-License-Identifier: GPL-3.0-only
"""Replay up to 60 s of WAV through the actual 706D worker, with no device access."""
import argparse
import math
import struct
import subprocess
import sys
from pathlib import Path

ENGINE = Path(__file__).resolve().parents[1] / 'engine/target/release/bt-haptics-engine.exe'


def settings(mode, speech=1, protect=True, harmonic=False, auto=False, db=0, focus=True):
    """706D factory rhythm and community Wukong. Keep in sync with ProfileStore/game-presets."""
    buf = bytearray(1552)

    def put(offset, *values):
        struct.pack_into('<'+'i'*len(values), buf, offset, *values)

    game = mode == 'adaptive'
    put(0, 1, 1, 1)
    put(24, 5 if game else 0)
    bands = [[5, 18, 52, 92, 55, 10, 0], [90, 100, 46, 8, 0, 0, 0], [22, 55, 90, 46, 12, 0, 0]]
    for i in range(6):
        pair = i // 2
        gain = ([54, 58, 100] if game else [42, 52, 100])[pair]
        threshold = ([5, 8, 10] if game else [2, 5, 14])[pair]
        put(36+i*44, gain, 100, threshold, int(not game), *(bands[pair] if not game else []))
    put(332, *([16, 22, 4, 4, 24, 24] if game else [16, 16, 3, 3, 20, 20]))
    put(360, speech << 4 | int(not protect) << 6 | int(harmonic) << 7 | int(auto) << 8 | int(focus) << 10 | (2048 if game else 4096))
    put(1548, db)
    return buf


def replay(pcm, mode, engine=ENGINE, live=False, **kwargs):
    return subprocess.run([engine, '--replay', mode + ('-live' if live else '')], input=settings(mode, **kwargs) + pcm,
                          stdout=subprocess.PIPE, check=True, timeout=75).stdout


if __name__ == '__main__':
    import numpy as np
    from scipy.io.wavfile import read
    from scipy.signal import resample_poly

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('wav', type=Path)
    parser.add_argument('--mode', choices=['adaptive', 'rhythm'], default='adaptive')
    parser.add_argument('--voice', choices=['off', 'balanced', 'strict'], default='balanced')
    parser.add_argument('--no-protection', action='store_true')
    parser.add_argument('--no-focus', action='store_true', help='Disable effects focus for a baseline comparison')
    parser.add_argument('--harmonic', action='store_true')
    parser.add_argument('--auto', action='store_true')
    parser.add_argument('--live', action='store_true', help='Feed the asynchronous worker in real-time 10 ms bursts')
    parser.add_argument('--db', type=int, choices=range(-24, 25), default=0)
    args = parser.parse_args()
    rate, data = read(args.wav)
    if not 8000 <= rate <= 384000 or not 0 < len(data) <= 60*rate:
        parser.error('Use 8–384 kHz audio up to 60 seconds')
    if data.ndim == 1:
        data = np.repeat(data[:, None], 2, axis=1)
    if data.shape[1] != 2:
        parser.error('Use mono or stereo WAV')
    if data.dtype.kind in 'iu':
        scale = 2.**(8*data.itemsize-1)
        data = data / scale - int(data.dtype.kind == 'u')
    gcd = math.gcd(48000, rate)
    audio = resample_poly(data, 48000//gcd, rate//gcd, axis=0)
    result = replay(audio.astype('<f4').tobytes(), args.mode, speech=['off','balanced','strict'].index(args.voice),
                    protect=not args.no_protection, harmonic=args.harmonic, auto=args.auto, db=args.db, live=args.live,
                    focus=not args.no_focus)
    sys.stdout.buffer.write(result)
