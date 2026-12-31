def calibration_picture(clip, grains=6, grain=0.05, room=128):
    """The clip's frames replaced by a 10-bit picture that moves: a textured
    one with `grains` kinds of grain, made once, out of which each frame cuts
    three bands that go two ways. A frame costs two copies, nothing else."""
    import random
    width, height, form = clip.width, clip.height, clip.format.id
    wide, high = width + 2 * room, height + 2 * room
    def noise(w, h, seed):
        blank = core.std.BlankClip(width=w, height=h, format=vs.GRAY8, length=1)
        def fill(n, f):
            made, rng = f.copy(), random.Random(seed)  # here: the same picture each time
            plane = made[0]
            for y in range(h):
                for x, value in enumerate(rng.randbytes(w)):
                    plane[y, x] = value
            return made
        return core.std.ModifyFrame(blank, blank, fill)
    def tiled(part):
        row = core.std.StackHorizontal([part] * -(-wide // part.width))
        return core.std.CropAbs(core.std.StackVertical([row] * -(-high // part.height)), wide, high)
    coarse = core.resize.Bicubic(noise(48, 27, 1), wide, high, format=vs.GRAY16)
    fine = tiled(core.resize.Bicubic(noise(96, 96, 2), 384, 384, format=vs.GRAY16))
    luma = core.std.Expr([coarse, fine], 'x 0.45 * y 0.2 * + 9000 +')
    made = []
    for seed in range(grains):
        layer = tiled(core.resize.Bicubic(noise(128, 128, 3 + seed), 192, 192, format=vs.GRAY16))
        one = core.std.Expr([luma, layer], f'x y 32768 - {grain} * +')
        one = core.std.Expr(core.std.ShufflePlanes([one] * 3, [0, 0, 0], vs.YUV), ['', 'x 0.3 * 22938 +', 'x -0.3 * 42598 +'])
        made.append(core.resize.Bilinear(one, format=form))
    kept = [frame for one in made for frame in one.frames()]
    base = core.std.BlankClip(width=wide, height=high, format=form, length=grains, keep=True)
    base = core.std.ModifyFrame(base, base, lambda n, f: kept[n])
    step, band = max(2, width // 480 * 2), height // 4 // 2 * 2
    def way(n, by):
        at = n * by % (4 * room)
        return min(at, 4 * room - at) // 2 * 2
    def moved(n):
        one, x, y = base[n % grains], way(n, step), way(n, max(2, step // 4 * 2))
        bands = ((band, x, 0), (height - 2 * band, 2 * room - x, band), (band, x, height - band))
        return core.std.StackVertical([core.std.CropAbs(one, width, tall, left, y + top) for tall, left, top in bands]) * (n + 1)
    # The source's own properties: mpv finds its frame and its time in them.
    return core.std.CopyFrameProps(core.std.FrameEval(core.std.BlankClip(clip, keep=True), moved), clip)
clip = calibration_picture(clip)
