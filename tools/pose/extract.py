"""One short clip per process. No decoded frames or source paths leave this worker."""
import json
import math
from pathlib import Path
import sys

import av
import mediapipe as mp
import numpy as np

# MediaPipe world points are in metres, relative to the hip midpoint.
LANDMARKS = (11, 12, 13, 14, 15, 16, 23, 24, 25, 26, 27, 28, 31, 32)
HZ = 15
PIXELS = 4096 * 2160


class ClipError(Exception):
    pass


def extract(path, model, start, duration):
    options = mp.tasks.vision.PoseLandmarkerOptions(
        base_options=mp.tasks.BaseOptions(model_asset_path=model),
        running_mode=mp.tasks.vision.RunningMode.VIDEO,
        num_poses=1)
    poses = []
    seen = 0
    # Restrict demuxing to local self-contained video containers. In
    # particular, never open a URL or follow references in a playlist.
    with path.open("rb") as source, av.open(source, options={
            "protocol_whitelist": "file", "format_whitelist": "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,avi"}) as video:
        stream = video.streams.video[0]
        stream.cctx.thread_count = 2
        if stream.cctx.width * stream.cctx.height > PIXELS:
            raise ClipError("Choose a clip no larger than 4K.")
        origin = float((stream.start_time or 0) * stream.time_base)
        if start:
            video.seek(int((origin + start) / stream.time_base), stream=stream)
        with mp.tasks.vision.PoseLandmarker.create_from_options(options) as detector:
            last = -1
            for decoded, frame in enumerate(video.decode(stream)):
                if decoded >= 3600:
                    raise ClipError("Shorten the clip or reduce the source frame rate.")
                if frame.pts is None:
                    continue
                t = float(frame.time) - origin - start
                if t >= duration:
                    break
                ms = round(t * 1000)
                if ms < 0 or ms <= last or ms < seen * 1000 / HZ - 1:
                    continue
                last = ms
                seen += 1
                if frame.width * frame.height > PIXELS:
                    raise ClipError("Choose a clip no larger than 4K.")
                scale = min(1, 768 / max(frame.width, frame.height))
                image = frame.reformat(width=max(1, int(frame.width * scale)),
                                       height=max(1, int(frame.height * scale)), format="rgb24")
                # Phone videos often encode portrait orientation as metadata.
                rgb = np.ascontiguousarray(np.rot90(image.to_ndarray(), round(frame.rotation / 90)))
                result = detector.detect_for_video(mp.Image(image_format=mp.ImageFormat.SRGB, data=rgb), ms)
                if not result.pose_world_landmarks:
                    continue
                points = result.pose_world_landmarks[0]
                sample = [[round(n, 5) for n in (p.x, p.z, -p.y, p.visibility or 0.)]
                          for p in (points[i] for i in LANDMARKS)]
                if all(math.isfinite(n) for p in sample for n in p):
                    poses.append([ms, sample])
    if len(poses) < 3 or len(poses) < seen / 3:
        raise ClipError("No reliable pose track. Try a well-lit full-body view of one person.")
    return dict(poses=poses, sampled=seen)


if __name__ == "__main__":
    path, model, offset, length = sys.argv[1:]
    try:
        output = extract(Path(path), model, float(offset), float(length))
    except ClipError as e:
        output = dict(error=str(e)[:240])
    except Exception:
        output = dict(error="Cannot decode this clip. Try a local H.264 MP4.")
    print(json.dumps(output, allow_nan=False))
