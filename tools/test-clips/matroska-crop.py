#!/usr/bin/env python3
"""Writes a crop into the first video track of a Matroska file that FFmpeg
made (FFmpeg's command line cannot): PixelCropTop, Bottom, Left and Right,
with the room taken out of the Void element after the SeekHead.

usage: matroska-crop.py IN OUT TOP BOTTOM LEFT RIGHT"""

import sys

SEGMENT = b"\x18\x53\x80\x67"
TRACKS = b"\x16\x54\xae\x6b"
TRACK_ENTRY = b"\xae"
VIDEO = b"\xe0"
VOID = b"\xec"
CROP = {"top": 0xBB, "bottom": 0xAA, "left": 0xCC, "right": 0xDD}


def length(data, at):
    """The bytes of the variable-length number at `at`."""
    count = 1
    while not data[at] & (0x80 >> (count - 1)):
        count += 1
    return count


def children(data, start, end):
    """(id, where the size stands, its bytes, where the body starts, size)."""
    at = start
    while at < end:
        name = length(data, at)
        size_at = at + name
        count = length(data, size_at)
        size = data[size_at] & (0xFF >> count)
        for k in range(1, count):
            size = size << 8 | data[size_at + k]
        body = size_at + count
        yield bytes(data[at:size_at]), size_at, count, body, size
        at = body + size


def find(data, start, end, wanted):
    for child in children(data, start, end):
        if child[0] == wanted:
            return child
    raise SystemExit(f"no element {wanted.hex()}")


def put_size(data, element, value):
    _, at, count, _, _ = element
    for k in range(count):
        data[at + k] = value >> (8 * (count - 1 - k)) & 0xFF
    data[at] |= 0x80 >> (count - 1)


def main():
    source, target = sys.argv[1:3]
    sides = dict(zip(("top", "bottom", "left", "right"), map(int, sys.argv[3:7])))
    with open(source, "rb") as file:
        data = bytearray(file.read())
    crop = b"".join(
        bytes([0x54, CROP[side], 0x82, value >> 8, value & 0xFF]) for side, value in sides.items()
    )
    body = find(data, 0, len(data), SEGMENT)[3]
    void = find(data, body, len(data), VOID)
    tracks = find(data, body, len(data), TRACKS)
    entry = find(data, tracks[3], tracks[3] + tracks[4], TRACK_ENTRY)
    video = find(data, entry[3], entry[3] + entry[4], VIDEO)
    end = video[3] + video[4]
    for element in (video, entry, tracks):
        put_size(data, element, element[4] + len(crop))
    data[end:end] = crop
    put_size(data, void, void[4] - len(crop))
    del data[void[3] : void[3] + len(crop)]
    with open(target, "wb") as file:
        file.write(data)


if __name__ == "__main__":
    main()
