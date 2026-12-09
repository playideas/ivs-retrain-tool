"""학습 데이터(IVS.DATASET.BUILDER)와 같은 전처리를 추론 때 재현한다. 빌더 C++ 코드를 그대로 옮겼다.

- blur_outside_cell: cell_damage/src/cell_blur.cc BlurOutsideCell (셀찍힘 Fault OD)
    셀 박스를 폭·높이 (1 + 2*margin)배로 키우고(중심 유지), 픽셀로 반올림(std::lround)한 영역만 원본으로 두고
    나머지는 GaussianBlur(ksize, sigma 0)
- pallet_crop: sortingmachine ComputePalletCrop + PalletCropMargin (소팅머신 셀 OD)
    팔레트 박스를 픽셀로 반올림하고 사방 (프레임 높이 // 36)px 넓혀 프레임 안으로 자른다
"""
import math

import cv2
import numpy as np


def lround(v: float) -> int:
    """C++ std::lround: .5는 0에서 먼 쪽으로"""
    return int(math.floor(v + 0.5)) if v >= 0 else -int(math.floor(-v + 0.5))


def pixel_rect(x1: float, y1: float, x2: float, y2: float, w: int, h: int, margin_px: int = 0):
    """dataset_common::BoxToPixelRect (픽셀 좌표 입력판). 반열린 구간 [x0, x1) x [y0, y1)"""
    clamp = lambda v, hi: max(0, min(hi, v))  # noqa: E731
    return (
        clamp(lround(x1) - margin_px, w),
        clamp(lround(y1) - margin_px, h),
        clamp(lround(x2) + margin_px, w),
        clamp(lround(y2) + margin_px, h),
    )


def blur_outside_cell(img: np.ndarray, cell, ksize: int = 31, margin=(0.0, 0.0)) -> np.ndarray:
    """cell: (x1, y1, x2, y2) 픽셀. margin: (가로 비율, 세로 비율), 각각 0~1"""
    mx, my = margin
    k = int(ksize)
    blurred = cv2.GaussianBlur(img, (k, k), 0)
    x1, y1, x2, y2 = cell
    cx, cy = (x1 + x2) / 2, (y1 + y2) / 2
    gw, gh = (x2 - x1) * (1 + 2 * mx), (y2 - y1) * (1 + 2 * my)
    h, w = img.shape[:2]
    a, b, c, d = pixel_rect(cx - gw / 2, cy - gh / 2, cx + gw / 2, cy + gh / 2, w, h)
    if c > a and d > b:
        blurred[b:d, a:c] = img[b:d, a:c]
    return blurred


def pallet_crop_rect(pallet, frame_w: int, frame_h: int):
    """pallet: (x1, y1, x2, y2) 픽셀 → 크롭 영역 (x0, y0, x1, y1)"""
    return pixel_rect(*pallet, frame_w, frame_h, frame_h // 36)
