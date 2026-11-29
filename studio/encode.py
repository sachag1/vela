"""Du rendu aux fichiers du site : finition des images (finish.py), puis
encodage des films et de leurs images fixes.

  python encode.py arrival
  python encode.py departure

Sorties dans site/video et site/img.
"""
import pathlib
import shutil
import subprocess
import sys

from PIL import Image

HERE = pathlib.Path(__file__).resolve().parent
SITE = HERE.parent / "site"
BLENDER = r"C:\Program Files\Blender Foundation\Blender 5.2\blender.exe"
FFMPEG = shutil.which("ffmpeg") or "ffmpeg"
FPS = 24

shot = sys.argv[1]
folder = HERE / "out" / shot
final = folder / "final"

# 1. La finition : refermeture de la boucle, éblouissement, tons, grain.
subprocess.run([BLENDER, "-b", "-P", str(HERE / "finish.py"), "--", "--shot", str(folder)], check=True,
               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
frames = sorted(final.glob("*.png"))
print(shot, len(frames), "images finies")

video = SITE / "video"
video.mkdir(exist_ok=True)
source = ["-framerate", str(FPS), "-i", str(final / "%04d.png")]
quiet = ["-hide_banner", "-loglevel", "error", "-y"]

# 2. H.264, lu partout.
subprocess.run([FFMPEG, *quiet, *source, "-c:v", "libx264", "-preset", "slower", "-crf", "22", "-tune", "film",
                "-pix_fmt", "yuv420p", "-profile:v", "high", "-movflags", "+faststart", "-an",
                str(video / f"{shot}.mp4")], check=True)
# 3. AV1 : le grain est retiré puis recréé à la lecture, d'où un fichier léger.
subprocess.run([FFMPEG, *quiet, *source, "-c:v", "libsvtav1", "-preset", "4", "-crf", "30",
                "-svtav1-params", "film-grain=10:film-grain-denoise=1:tune=0", "-pix_fmt", "yuv420p10le", "-an",
                str(video / f"{shot}.webm")], check=True)

# 4. Les images fixes : celle que l'on voit avant le film (sa première image).
first = Image.open(frames[0]).convert("RGB")
first.save(SITE / "img" / f"{shot}.jpg", quality=88, optimize=True, progressive=True)
if shot == "arrival":
    first.resize((1200, 675), Image.LANCZOS).crop((0, 22, 1200, 652)).save(SITE / "img" / "og.jpg", quality=88, optimize=True)
for path in (video / f"{shot}.mp4", video / f"{shot}.webm", SITE / "img" / f"{shot}.jpg"):
    print(path.name, round(path.stat().st_size / 1e6, 2), "Mo")
