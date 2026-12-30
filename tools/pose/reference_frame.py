"""Decode one local reference, retaining its presentation timestamp and alpha."""
import json
from pathlib import Path
import sys

import av
import numpy as np


def decode(source, seconds, output):
    formats = "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,avi,png_pipe,jpeg_pipe,webp_pipe,bmp_pipe"
    with source.open("rb") as raw, av.open(raw, options={
            "protocol_whitelist": "file", "format_whitelist": formats}) as media:
        stream = media.streams.video[0]
        stream.cctx.thread_count = 2
        if stream.cctx.width * stream.cctx.height > 4096 * 4096:
            raise ValueError("Reference exceeds 16 megapixels.")
        origin = float((stream.start_time or 0) * stream.time_base)
        if media.format.name.endswith("_pipe"):
            seconds = 0
        if seconds > 0:
            media.seek(int((seconds + origin) / stream.time_base), stream=stream)
        nearest, when = None, 0
        for frame in media.decode(stream):
            t = (float(frame.time) - origin) if frame.pts is not None else 0
            if nearest is None or abs(t-seconds) < abs(when-seconds):
                nearest, when = frame, t
            if t >= seconds:
                break
        if nearest is None:
            raise ValueError("No reference frame.")
        scale = min(1., 2048 / max(nearest.width, nearest.height))
        pixels = nearest.reformat(width=max(1, round(nearest.width*scale)),
                                  height=max(1, round(nearest.height*scale)), format="rgba").to_ndarray()
        np.save(output, np.rot90(pixels, round(nearest.rotation / 90)), allow_pickle=False)
        return dict(time=when, dimensions=[nearest.width, nearest.height])


if __name__ == "__main__":
    try:
        print(json.dumps(decode(Path(sys.argv[1]), float(sys.argv[2]), sys.argv[3])))
    except Exception as error:
        print(json.dumps(dict(error=f"Cannot decode this local image or video. {error}")))
