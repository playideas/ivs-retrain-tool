"""셀 찍힘 개소별 Fault OD (meta.json "adapter": "CellFault")

학습 데이터는 IVS.DATASET.BUILDER cd_dataset_build --fault-blur로 만든다. 추론 때도 같은 처리를 한다:
현재 편집 중인 셀 박스(context.boxes의 class_key "cell", 프레임당 1개) 바깥을 흐린 뒤 YOLO로 찍힘을 찾는다.
블러 값은 meta.json "preprocess" {"ksize", "margin": [가로, 세로]}.
"""
from ..protocol import RpcError
from .imageio import read_bgr
from .preprocess import blur_outside_cell
from .ultralytics_adapter import UltralyticsAdapter


class Adapter(UltralyticsAdapter):
    def load(self, model_dir, meta):
        pre = meta.get("preprocess") or {}
        self.ksize = int(pre.get("ksize", 31))
        self.margin = tuple(pre.get("margin", [0.0, 0.0]))
        self.cell_key = pre.get("cell_class", "cell")
        return super().load(model_dir, meta)

    def infer(self, image_path, context):
        cells = [
            (b["x1"], b["y1"], b["x2"], b["y2"])
            for b in (context or {}).get("boxes", [])
            if b.get("class_key") == self.cell_key
        ]
        if not cells:
            raise RpcError("INVALID_PARAMS", "셀 박스가 없습니다. 셀 박스를 먼저 그리거나 셀 검출 모델로 추론하세요.")
        if len(cells) > 1:
            raise RpcError("INVALID_PARAMS", "셀 박스가 2개 이상입니다. 셀 박스를 하나만 남기고 추론하세요.")
        img = blur_outside_cell(read_bgr(image_path), cells[0], self.ksize, self.margin)
        return self._predict(img)
