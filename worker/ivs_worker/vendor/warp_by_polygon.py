"""Warp images using a 4-point COCO polygon drawn on a reference image.

The polygon is normalized by the reference image size, so the same warp
can be applied to target images of any resolution.

Destination rectangle (dst):
    width  = mean(top edge, bottom edge)
    height = mean(left edge, right edge)
    center = intersection of the two diagonals of the polygon

Outputs:
    <output>/frame/<name>    warped frame
    <output>/compare/<name>  original (top) + warped (bottom)
    <output>/warp_params.json  normalized src/dst points for reuse

By default dst is uniformly scaled and shifted to stay inside the frame
(--fit-margin), so the socket area is never clipped. With --expand, dst
is computed from the src points only (no fitting) and the canvas grows to
hold the whole warped frame.

Example:
    python warp_by_polygon.py \
        --ref ref.png --coco ref_polygon.json \
        --input ./frames --output ./warped
"""

import argparse
import json
import logging
from pathlib import Path

import cv2
import numpy as np

IMG_EXTS = {".png", ".jpg", ".jpeg", ".bmp", ".tif", ".tiff"}
COLOR_SRC = (0, 165, 255)  # orange (BGR)
COLOR_DST = (255, 140, 0)  # blue (BGR)
COMPARE_GAP = 10  # px gap between top/bottom panels

logger = logging.getLogger("warp_by_polygon")


# ---------------------------------------------------------------------------
# I/O helpers (unicode-safe paths)
# ---------------------------------------------------------------------------
def imread(path):
    """Read an image; works with non-ASCII paths."""
    data = np.fromfile(str(path), dtype=np.uint8)
    img = cv2.imdecode(data, cv2.IMREAD_COLOR)
    if img is None:
        raise IOError(f"Failed to read image: {path}")
    return img


def imwrite(path, img):
    """Write an image; works with non-ASCII paths."""
    path = Path(path)
    ok, buf = cv2.imencode(path.suffix or ".png", img)
    if not ok:
        raise IOError(f"Failed to encode image: {path}")
    buf.tofile(str(path))


# ---------------------------------------------------------------------------
# Polygon handling
# ---------------------------------------------------------------------------
def load_coco_polygon(coco_path, ann_id=None):
    """Load a 4-point polygon and its image size from a COCO json.

    Args:
        coco_path: Path to the COCO annotation file.
        ann_id: Annotation id to use. If None, the first annotation whose
            segmentation has exactly 4 points is used.

    Returns:
        (points [4, 2] float64 in pixels, (width, height) or None)
    """
    with open(coco_path, "r", encoding="utf-8") as f:
        coco = json.load(f)

    anns = coco.get("annotations", [])
    if ann_id is not None:
        anns = [a for a in anns if a.get("id") == ann_id]
        if not anns:
            raise ValueError(f"Annotation id {ann_id} not found")

    for ann in anns:
        seg = ann.get("segmentation")
        if not isinstance(seg, list) or not seg:
            continue  # skip RLE or empty
        poly = seg[0] if isinstance(seg[0], list) else seg
        if len(poly) != 8:
            continue
        pts = np.asarray(poly, dtype=np.float64).reshape(4, 2)

        size = None
        img_id = ann.get("image_id")
        for img in coco.get("images", []):
            if img.get("id") == img_id and "width" in img and "height" in img:
                size = (int(img["width"]), int(img["height"]))
                break
        logger.info("Using annotation id=%s", ann.get("id"))
        return pts, size

    raise ValueError("No 4-point polygon found in the COCO file")


def order_points(pts):
    """Order 4 points as TL, TR, BR, BL (robust to rotation).

    Points are sorted clockwise (in image coordinates) around the centroid,
    then rotated so that the point with the smallest x + y comes first.
    """
    pts = np.asarray(pts, dtype=np.float64)
    center = pts.mean(axis=0)
    angles = np.arctan2(pts[:, 1] - center[1], pts[:, 0] - center[0])
    pts = pts[np.argsort(angles)]  # clockwise on screen (y axis down)
    start = int(np.argmin(pts.sum(axis=1)))
    return np.roll(pts, -start, axis=0)


def diagonal_center(quad):
    """Intersection of diagonals TL-BR and TR-BL."""
    tl, tr, br, bl = np.asarray(quad, dtype=np.float64)
    d1, d2 = br - tl, bl - tr
    t = np.linalg.solve(np.array([d1, -d2]).T, tr - tl)
    return tl + t[0] * d1


def make_dst(src):
    """Axis-aligned rectangle: mean edge lengths, centered at diagonals."""
    tl, tr, br, bl = src
    w = (np.linalg.norm(tr - tl) + np.linalg.norm(br - bl)) / 2
    h = (np.linalg.norm(bl - tl) + np.linalg.norm(br - tr)) / 2
    cx, cy = diagonal_center(src)
    return np.array(
        [
            [cx - w / 2, cy - h / 2],
            [cx + w / 2, cy - h / 2],
            [cx + w / 2, cy + h / 2],
            [cx - w / 2, cy + h / 2],
        ]
    )


def fit_dst(dst_norm, margin=0.02):
    """Scale and shift dst so it stays inside [margin, 1 - margin].

    A uniform scale on normalized x/y keeps the pixel aspect ratio of dst.

    Returns:
        (fitted dst [4, 2], applied scale)
    """
    lo, hi = dst_norm.min(axis=0), dst_norm.max(axis=0)
    center = (lo + hi) / 2
    scale = float(min(1.0, *((1 - 2 * margin) / (hi - lo))))
    fitted = (dst_norm - center) * scale
    # Clamp the center so the whole box lies inside the margin
    c = np.clip(
        center, margin - fitted.min(axis=0), 1 - margin - fitted.max(axis=0)
    )
    return fitted + c, scale


def build_normalized_params(
    ref_size, polygon_px, coco_size=None, fit_margin=0.02, warn_clip=True
):
    """Normalize the polygon by the reference size and build src/dst.

    Note: dst is computed in pixel space of the reference image (so the
    mean edge lengths respect the real aspect ratio) and then normalized.
    If fit_margin is not None, dst is fitted inside the frame.

    Returns:
        (src_norm, dst_norm, fit scale)
    """
    ref_w, ref_h = ref_size
    if coco_size is not None and tuple(coco_size) != (ref_w, ref_h):
        logger.warning(
            "COCO image size %s differs from reference image "
            "size %s; normalizing by the reference image size",
            coco_size,
            (ref_w, ref_h),
        )

    src_px = order_points(polygon_px)
    dst_px = make_dst(src_px)
    size = np.array([ref_w, ref_h], dtype=np.float64)
    src_norm, dst_norm = src_px / size, dst_px / size

    fit_scale = 1.0
    if fit_margin is not None:
        outside = (
            dst_norm.min() < fit_margin or dst_norm.max() > 1 - fit_margin
        )
        dst_norm, fit_scale = fit_dst(dst_norm, fit_margin)
        if outside:
            logger.info(
                "dst fitted inside frame: scale=%.4f, margin=%.3f",
                fit_scale,
                fit_margin,
            )
    elif warn_clip and (dst_norm.min() < 0 or dst_norm.max() > 1):
        logger.warning(
            "dst goes outside the frame; edges will be clipped "
            "(use fitting or --expand)"
        )
    return src_norm, dst_norm, fit_scale


# ---------------------------------------------------------------------------
# Warp
# ---------------------------------------------------------------------------
def warp_image(img, src_norm, dst_norm, expand=False):
    """Warp one image with normalized src/dst points.

    Args:
        img: BGR image.
        src_norm: [4, 2] normalized source points (TL, TR, BR, BL).
        dst_norm: [4, 2] normalized destination points.
        expand: If True, enlarge the canvas so the whole input frame is
            visible; otherwise keep the input size.

    Returns:
        (warped image, src in px, dst in px on the output canvas)
    """
    h, w = img.shape[:2]
    scale = np.array([w, h], dtype=np.float64)
    src = (src_norm * scale).astype(np.float32)
    dst = (dst_norm * scale).astype(np.float32)
    h_mat = cv2.getPerspectiveTransform(src, dst)

    out_size = (w, h)
    if expand:
        corners = np.float32([[0, 0], [w, 0], [w, h], [0, h]])
        mapped = cv2.perspectiveTransform(corners[None], h_mat)[0]
        x_min, y_min = np.floor(mapped.min(axis=0)).astype(int)
        x_max, y_max = np.ceil(mapped.max(axis=0)).astype(int)
        shift = np.array(
            [[1, 0, -x_min], [0, 1, -y_min], [0, 0, 1]], dtype=np.float64
        )
        h_mat = shift @ h_mat
        dst = dst - np.float32([x_min, y_min])
        out_size = (int(x_max - x_min), int(y_max - y_min))

    warped = cv2.warpPerspective(
        img,
        h_mat,
        out_size,
        flags=cv2.INTER_LINEAR,
        borderMode=cv2.BORDER_CONSTANT,
        borderValue=(0, 0, 0),
    )
    return warped, src, dst


# ---------------------------------------------------------------------------
# Visualization
# ---------------------------------------------------------------------------
def draw_quad(img, quad, color):
    """Draw a closed quad with corner dots; line width scales with size."""
    out = img.copy()
    thick = max(2, int(round(max(img.shape[:2]) / 500)))
    pts = np.int32(np.round(quad)).reshape(-1, 1, 2)
    cv2.polylines(out, [pts], True, color, thick, cv2.LINE_AA)
    for x, y in pts.reshape(-1, 2):
        cv2.circle(out, (int(x), int(y)), thick * 3, color, -1, cv2.LINE_AA)
    return out


def stack_vertical(top, bottom, gap=COMPARE_GAP):
    """Stack two images vertically, padding to the same width."""
    width = max(top.shape[1], bottom.shape[1])

    def pad(img):
        if img.shape[1] == width:
            return img
        canvas = np.full((img.shape[0], width, 3), 255, np.uint8)
        x0 = (width - img.shape[1]) // 2
        canvas[:, x0 : x0 + img.shape[1]] = img
        return canvas

    spacer = np.full((gap, width, 3), 255, np.uint8)
    return np.vstack([pad(top), spacer, pad(bottom)])


# ---------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------
def parse_args():
    """Parse command line arguments."""
    p = argparse.ArgumentParser(
        description="Warp images using a 4-point COCO polygon."
    )
    p.add_argument(
        "--ref",
        required=True,
        type=Path,
        help="Reference image the polygon was drawn on",
    )
    p.add_argument(
        "--coco",
        required=True,
        type=Path,
        help="COCO json with a 4-point polygon",
    )
    p.add_argument(
        "--input", required=True, type=Path, help="Folder of images to warp"
    )
    p.add_argument(
        "--output",
        required=True,
        type=Path,
        help="Output folder (compare/ and frame/ are created)",
    )
    p.add_argument(
        "--ann-id",
        type=int,
        default=None,
        help="Annotation id to use (default: first 4-point one)",
    )
    p.add_argument(
        "--fit-margin",
        type=float,
        default=0.02,
        help="Fit dst inside the frame with this normalized "
        "margin (default: 0.02)",
    )
    p.add_argument(
        "--no-fit",
        action="store_true",
        help="Disable dst fitting (edges may be clipped)",
    )
    p.add_argument(
        "--expand",
        action="store_true",
        help="Expand canvas to show the whole warped frame",
    )
    p.add_argument(
        "--recursive",
        action="store_true",
        help="Search the input folder recursively",
    )
    return p.parse_args()


def list_images(folder, recursive=False):
    """List image files in a folder."""
    pattern = "**/*" if recursive else "*"
    return sorted(
        p
        for p in folder.glob(pattern)
        if p.is_file() and p.suffix.lower() in IMG_EXTS
    )


def main():
    """Entry point."""
    logging.basicConfig(
        level=logging.INFO, format="%(levelname)s: %(message)s"
    )
    args = parse_args()

    ref = imread(args.ref)
    ref_h, ref_w = ref.shape[:2]
    polygon, coco_size = load_coco_polygon(args.coco, args.ann_id)
    # --expand already keeps the whole frame, so dst fitting is not needed
    fit_margin = None if args.no_fit or args.expand else args.fit_margin
    src_norm, dst_norm, fit_scale = build_normalized_params(
        (ref_w, ref_h),
        polygon,
        coco_size,
        fit_margin,
        warn_clip=not args.expand,
    )
    logger.info(
        "src (normalized, TL/TR/BR/BL): %s", np.round(src_norm, 4).tolist()
    )
    logger.info(
        "dst (normalized, TL/TR/BR/BL): %s", np.round(dst_norm, 4).tolist()
    )

    frame_dir = args.output / "frame"
    compare_dir = args.output / "compare"
    frame_dir.mkdir(parents=True, exist_ok=True)
    compare_dir.mkdir(parents=True, exist_ok=True)

    # Save parameters so the same warp can be reused at inference time
    params = {
        "reference": str(args.ref),
        "reference_size": [ref_w, ref_h],
        "order": "TL, TR, BR, BL",
        "src_normalized": src_norm.tolist(),
        "dst_normalized": dst_norm.tolist(),
        "fit_margin": fit_margin,
        "fit_scale": fit_scale,
        "expand": bool(args.expand),
    }
    with open(args.output / "warp_params.json", "w", encoding="utf-8") as f:
        json.dump(params, f, indent=2, ensure_ascii=False)

    images = list_images(args.input, args.recursive)
    if not images:
        logger.warning("No images found in %s", args.input)
        return

    n_ok = 0
    for path in images:
        try:
            img = imread(path)
            warped, src, dst = warp_image(img, src_norm, dst_norm, args.expand)
            rel = path.relative_to(args.input)
            out_frame = frame_dir / rel
            out_compare = (compare_dir / rel).with_suffix(".jpg")
            out_frame.parent.mkdir(parents=True, exist_ok=True)
            out_compare.parent.mkdir(parents=True, exist_ok=True)

            imwrite(out_frame, warped)
            compare = stack_vertical(
                draw_quad(img, src, COLOR_SRC),
                draw_quad(warped, dst, COLOR_DST),
            )
            imwrite(out_compare, compare)
            n_ok += 1
        except (IOError, cv2.error) as e:
            logger.error("Skip %s: %s", path, e)

    logger.info("Done: %d/%d images -> %s", n_ok, len(images), args.output)


if __name__ == "__main__":
    main()
