"""4점 보정 (설계 9장): 현장 코드 vendor/warp_by_polygon.py를 그대로 불러 쓴다.

- 계산: build_normalized_params((ref_w, ref_h), points, None, fit_margin)
- 적용: warp_image(img, src_norm, dst_norm, expand)
여기서는 입출력(한글 경로, 포맷별 저장, 진행·취소)만 맡는다.
"""
import base64
import logging
from pathlib import Path

import cv2
import numpy as np

from .protocol import RpcError
from .vendor import warp_by_polygon as wbp

log = logging.getLogger("ivs_worker.warp")

PREVIEW_MAX = 1280


def _read(path: str) -> np.ndarray:
    try:
        return wbp.imread(path)
    except (IOError, OSError) as e:
        if not Path(path).is_file():
            raise RpcError("FILE_NOT_FOUND", "이미지 파일이 없습니다.", path)
        raise RpcError("DECODE_FAILED", "이미지를 해석할 수 없습니다.", f"{path}: {e}")


def _points(params: dict) -> np.ndarray:
    pts = params.get("points")
    try:
        arr = np.asarray(pts, dtype=np.float64).reshape(4, 2)
    except Exception:
        raise RpcError("INVALID_PARAMS", "점 4개가 필요합니다.", repr(pts))
    if not np.isfinite(arr).all():
        raise RpcError("INVALID_PARAMS", "점 좌표가 올바르지 않습니다.", repr(pts))
    return arr


def is_convex_quad(pts: np.ndarray) -> bool:
    """자동 정렬(TL,TR,BR,BL) 뒤의 네 점이 볼록 사각형인지. 세 점이 한 직선 위면 False."""
    q = wbp.order_points(pts)
    signs = []
    for i in range(4):
        a, b, c = q[i], q[(i + 1) % 4], q[(i + 2) % 4]
        cross = (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0])
        area_scale = max(np.linalg.norm(b - a) * np.linalg.norm(c - b), 1e-9)
        if abs(cross) / area_scale < 1e-3:  # 거의 한 직선
            return False
        signs.append(cross > 0)
    return all(signs) or not any(signs)


def compute(ref_size, pts: np.ndarray, fit_margin: float, expand: bool, reference: str):
    """warp_params.json과 같은 내용을 만든다."""
    if not is_convex_quad(pts):
        raise RpcError("INVALID_PARAMS", "팔레트 네 모서리를 다시 찍어 주세요.", "볼록 사각형이 아님")
    margin = None if expand else float(fit_margin)
    src_norm, dst_norm, fit_scale = wbp.build_normalized_params(ref_size, pts, None, margin, warn_clip=not expand)
    return {
        "reference": reference,
        "reference_size": [int(ref_size[0]), int(ref_size[1])],
        "order": "TL, TR, BR, BL",
        "src_normalized": src_norm.tolist(),
        "dst_normalized": dst_norm.tolist(),
        "fit_margin": margin,
        "fit_scale": fit_scale,
        "expand": bool(expand),
    }


def _norm(params: dict):
    try:
        src = np.asarray(params["src_normalized"], dtype=np.float64).reshape(4, 2)
        dst = np.asarray(params["dst_normalized"], dtype=np.float64).reshape(4, 2)
        return src, dst, bool(params.get("expand", False))
    except Exception as e:
        raise RpcError("INVALID_PARAMS", "보정 값이 올바르지 않습니다.", str(e))


def preview(params: dict) -> dict:
    path = params.get("image_path") or ""
    img = _read(path)
    h, w = img.shape[:2]
    p = compute((w, h), _points(params), params.get("fit_margin", 0.02), bool(params.get("expand", False)), Path(path).name)
    src_norm, dst_norm, expand = _norm(p)
    warped, src_px, dst_px = wbp.warp_image(img, src_norm, dst_norm, expand)
    # warp_image가 쓴 src·dst 픽셀 좌표로 다시 구하면 expand의 평행이동까지 포함된다
    matrix = cv2.getPerspectiveTransform(np.float32(src_px), np.float32(dst_px))
    out = {
        "params": p,
        "matrix": matrix.tolist(),
        "output_size": [int(warped.shape[1]), int(warped.shape[0])],
        "jpeg_base64": None,
    }
    if params.get("image", True):
        vis = wbp.draw_quad(warped, dst_px, wbp.COLOR_DST)
        s = min(1.0, PREVIEW_MAX / max(vis.shape[:2]))
        if s < 1.0:
            vis = cv2.resize(vis, (round(vis.shape[1] * s), round(vis.shape[0] * s)), interpolation=cv2.INTER_AREA)
        ok, buf = cv2.imencode(".jpg", vis, [cv2.IMWRITE_JPEG_QUALITY, 90])
        if ok:
            out["jpeg_base64"] = base64.b64encode(buf.tobytes()).decode("ascii")
    return out


def _write(path: Path, img: np.ndarray, jpeg_quality: int):
    ext = path.suffix.lower()
    opts = [cv2.IMWRITE_JPEG_QUALITY, int(jpeg_quality)] if ext in (".jpg", ".jpeg") else []
    ok, buf = cv2.imencode(ext, img, opts)
    if not ok:
        raise RpcError("INTERNAL", "보정 이미지를 저장하지 못했습니다.", str(path))
    buf.tofile(str(path))


def apply_batch(params: dict, job, emit) -> dict:
    """이미지마다 같은 정규화 좌표로 warp_image. 1장마다 취소를 확인한다."""
    items = params.get("items") or []
    src_norm, dst_norm, expand = _norm(params.get("params") or {})
    q = int(params.get("jpeg_quality", 95))
    total = len(items)
    for i, it in enumerate(items):
        if job.cancelled.is_set():
            raise RpcError("CANCELLED", "취소되었습니다.")
        src, dst = it.get("src") or "", Path(it.get("dst") or "")
        if dst.exists():
            raise RpcError("INVALID_PARAMS", "대상 파일이 이미 있습니다.", str(dst))
        img = _read(src)
        warped, _, _ = wbp.warp_image(img, src_norm, dst_norm, expand)
        _write(dst, warped, q)
        emit(done=i + 1, total=total)
    return {"written": total}
