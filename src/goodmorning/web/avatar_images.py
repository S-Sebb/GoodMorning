"""Private, validated custom secretary images per account: day and night scenes and a round profile."""

import base64
import hashlib
import io
import json
import re
import threading
import warnings
from collections import OrderedDict
from pathlib import Path

from goodmorning.runtime_files import atomic_text

MAX_AVATAR_BYTES = 5 * 1024 * 1024
# The night scene keeps the original single-image file so earlier uploads stay valid.
VARIANTS = {
    "night": "website-avatar-image.json",
    "day": "website-avatar-image-day.json",
    "profile": "website-avatar-image-profile.json",
}
AVATAR_UPLOAD_ROUTE = re.compile(r"/api/avatar/upload/(day|night|profile)")

_DIGEST_CACHE_MAX = 256
_DIGEST_CACHE_LOCK = threading.Lock()
# path_str -> (st_ino, st_mtime_ns, st_size, sha256)
_DIGEST_CACHE: OrderedDict[str, tuple[int, int, int, str]] = OrderedDict()


def image_path(runtime, variant="night"):
    path = Path(runtime) / VARIANTS[variant]
    if path.is_symlink():
        raise ValueError("Unsafe avatar storage")
    return path


def _cache_digest(path_str: str, st, digest: str) -> None:
    with _DIGEST_CACHE_LOCK:
        _DIGEST_CACHE[path_str] = (st.st_ino, st.st_mtime_ns, st.st_size, digest)
        _DIGEST_CACHE.move_to_end(path_str)
        while len(_DIGEST_CACHE) > _DIGEST_CACHE_MAX:
            _DIGEST_CACHE.popitem(last=False)


def _cached_digest(path_str: str, st) -> str | None:
    with _DIGEST_CACHE_LOCK:
        entry = _DIGEST_CACHE.get(path_str)
        if entry is not None and entry[:3] == (st.st_ino, st.st_mtime_ns, st.st_size):
            _DIGEST_CACHE.move_to_end(path_str)
            return entry[3]
    return None


def read_image(runtime, variant="night"):
    path = image_path(runtime, variant)
    try:
        st = path.stat()
        if st.st_size > 8 * 1024 * 1024:
            raise ValueError("Invalid avatar image")
        data = base64.b64decode(json.loads(path.read_text())["png"], validate=True)
    except FileNotFoundError:
        with _DIGEST_CACHE_LOCK:
            _DIGEST_CACHE.pop(str(path), None)
        return None
    except (KeyError, TypeError, ValueError) as error:
        raise ValueError("Invalid avatar image") from error
    digest = hashlib.sha256(data).hexdigest()
    _cache_digest(str(path), st, digest)
    return digest, data


def read_digest(runtime, variant="night"):
    path = image_path(runtime, variant)
    path_str = str(path)
    try:
        st = path.stat()
    except FileNotFoundError:
        with _DIGEST_CACHE_LOCK:
            _DIGEST_CACHE.pop(path_str, None)
        return None
    if st.st_size > 8 * 1024 * 1024:
        raise ValueError("Invalid avatar image")
    cached = _cached_digest(path_str, st)
    if cached is not None:
        return cached
    image = read_image(runtime, variant)
    return image[0] if image else None


def find_image(runtime, digest):
    for variant in VARIANTS:
        if read_digest(runtime, variant) == digest:
            image = read_image(runtime, variant)
            if image and image[0] == digest:
                return image[1]
    return None


def save_image(runtime, data, variant="night"):
    from PIL import Image, ImageOps

    if not 0 < len(data) <= MAX_AVATAR_BYTES:
        raise ValueError("Invalid avatar image size")
    image_path(runtime, variant)
    for other in VARIANTS:
        image_path(runtime, other)
    try:
        with warnings.catch_warnings():
            warnings.simplefilter("error", Image.DecompressionBombWarning)
            with Image.open(io.BytesIO(data), formats=("PNG", "JPEG", "WEBP")) as image:
                if image.width * image.height > 16_000_000:
                    raise ValueError("Avatar image is too large")
                image.load()
                portrait = ImageOps.exif_transpose(image)
                has_alpha = portrait.mode in ("RGBA", "LA", "PA") or (
                    portrait.mode in ("P", "RGB", "L")
                    and "transparency" in portrait.info
                )
                if has_alpha:
                    rgba = portrait.convert("RGBA")
                    alpha_min, _ = rgba.getchannel("A").getextrema()
                    portrait = rgba.convert("RGB") if alpha_min == 255 else rgba
                else:
                    portrait = portrait.convert("RGB")
                if variant == "profile":
                    portrait = ImageOps.fit(
                        portrait, (512, 512), Image.Resampling.LANCZOS
                    )
                portrait.thumbnail((1024, 1024), Image.Resampling.LANCZOS)
                portrait.info.clear()
                output = io.BytesIO()
                portrait.save(output, format="PNG", compress_level=4)
    except (
        OSError,
        ValueError,
        Image.DecompressionBombWarning,
        Image.DecompressionBombError,
    ) as error:
        raise ValueError("Use a PNG, JPEG or WebP image") from error
    atomic_text(
        image_path(runtime, variant),
        json.dumps({"png": base64.b64encode(output.getvalue()).decode("ascii")}) + "\n",
    )


def image_urls(runtime):
    """Uploaded images with fallbacks, or None before any upload. A missing profile stays None."""
    urls = {}
    for variant in VARIANTS:
        digest = read_digest(runtime, variant)
        urls[variant] = "/api/avatar/image/" + digest + ".png" if digest else None
    if not any(urls.values()):
        return None
    return {
        "day": urls["day"] or urls["night"] or urls["profile"],
        "night": urls["night"] or urls["day"] or urls["profile"],
        "profile": urls["profile"],
    }
