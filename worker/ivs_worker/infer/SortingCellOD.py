"""소팅머신 셀 OD (meta.json "adapter": "SortingCellOD")

학습 데이터는 IVS.DATASET.BUILDER sm_dataset_build의 cell_od(팔레트 박스 + 높이/36 px 여백으로 자른 이미지)다.
추론 때도 같은 크롭을 한다: 현재 편집 중인 팔레트 계열 박스(Base·Pallet·Dirty) 하나를 기준으로 자르고,
검출한 셀 박스를 프레임 좌표로 되돌린다. 셀 → OK로 표시한다(설계 11.2 [TBD], class_map으로 바꿀 수 있음).
"""
from ..protocol import RpcError
from .imageio import read_bgr
from .preprocess import pallet_crop_rect
from .ultralytics_adapter import UltralyticsAdapter

PALLET_KEYS = ("Base", "Pallet", "Dirty")


class Adapter(UltralyticsAdapter):
    def infer(self, image_path, context):
        pallets = [
            (b["x1"], b["y1"], b["x2"], b["y2"])
            for b in (context or {}).get("boxes", [])
            if b.get("class_key") in PALLET_KEYS
        ]
        if not pallets:
            if any(b.get("class_key") == "Blocked" for b in (context or {}).get("boxes", [])):
                raise RpcError("INVALID_PARAMS", "Blocked 프레임이라 셀을 찾지 않습니다.")
            raise RpcError("INVALID_PARAMS", "팔레트 박스가 없습니다. 팔레트 박스를 먼저 그리거나 KFD 모델로 추론하세요.")
        if len(pallets) > 1:
            raise RpcError("INVALID_PARAMS", "팔레트 박스가 2개 이상입니다. 하나만 남기고 추론하세요.")
        img = read_bgr(image_path)
        h, w = img.shape[:2]
        x0, y0, x1, y1 = pallet_crop_rect(pallets[0], w, h)
        if x1 <= x0 or y1 <= y0:
            raise RpcError("INVALID_PARAMS", "팔레트 박스가 너무 작습니다.")
        out = self._predict(img[y0:y1, x0:x1].copy())
        for b in out:
            b["x1"] += x0
            b["x2"] += x0
            b["y1"] += y0
            b["y2"] += y0
        return out
