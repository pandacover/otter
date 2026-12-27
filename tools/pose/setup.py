"""One-time Windows setup. Run with Python 3.13 from the Zero source tree."""
import hashlib
import os
from pathlib import Path
import subprocess
import urllib.request
import venv

root = Path(os.environ["LOCALAPPDATA"]) / "com.pandacover.zero" / "pose-v1"
url = "https://storage.googleapis.com/mediapipe-models/pose_landmarker/pose_landmarker_lite/float16/1/pose_landmarker_lite.task"
expected = "59929e1d1ee95287735ddd833b19cf4ac46d29bc7afddbbf6753c459690d574a"
with urllib.request.urlopen(url, timeout=90) as response:
    model = response.read(6_000_000)
if hashlib.sha256(model).hexdigest() != expected:
    raise ValueError("Unexpected pose model. Setup stopped.")
venv.create(root, with_pip=True)
subprocess.run([root / "Scripts/python.exe", "-I", "-m", "pip", "install",
                "--only-binary=:all:", "mediapipe==1.5.0", "av==19.1.0"], check=True)
temp = root / "pose.task.part"
temp.write_bytes(model)
temp.replace(root / "pose.task")
print("Studio pose extraction is ready.")
