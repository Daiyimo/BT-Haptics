# SPDX-License-Identifier: GPL-3.0-only
"""Loopback BTH1 sender. Running with a WAV drives an opted-in, active session."""
import argparse
import socket
import struct
import time
import wave


class Adapter:
    def __init__(self):
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.seq = 0

    def _send(self, kind, data):
        header = struct.pack('<4sIQB', b'BTH1', self.seq, time.time_ns() // 1_000_000, kind)
        self.sock.sendto(header + data, ('127.0.0.1', 5301))
        self.seq = (self.seq + 1) & 0xffffffff

    def native(self, lb, rb, left, right, lt, rt):
        """Six unsigned bytes, 0..255. Refresh at least once every 100 ms."""
        self._send(1, bytes([lb, rb, left, right, lt, rt]))

    def audio(self, pcm):
        """5 ms, 48 kHz stereo signed 16-bit little endian."""
        if len(pcm) != 960:
            raise ValueError('expected 240 stereo frames')
        self._send(2, pcm)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('wav')
    args = parser.parse_args()
    with wave.open(args.wav, 'rb') as audio:
        if (audio.getnchannels(), audio.getsampwidth(), audio.getframerate()) != (2, 2, 48000):
            parser.error('expected 48 kHz stereo PCM16')
        sender = Adapter()
        deadline = time.perf_counter()
        while data := audio.readframes(240):
            sender.audio(data.ljust(960, b'\0'))
            deadline += .005
            time.sleep(max(0., deadline - time.perf_counter()))
        for _ in range(4):
            sender.audio(bytes(960))
            time.sleep(.005)
