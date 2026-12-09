"""format "ultralytics" 기본 어댑터 (설계 11.2 로드 방식)

ultralytics.YOLO(model.pt)로 로드하고 predict(conf, iou, imgsz) 결과를 쓴다. NMS는 ultralytics가 한다.
class_map(모델 출력 번호 → 프로파일 클래스 key)은 meta.json에 둔다.
"""
import logging
from pathlib import Path

import numpy as np

from ..protocol import RpcError
from .imageio import read_bgr

log = logging.getLogger("ivs_worker.infer.ultralytics")


class UltralyticsAdapter:
    def __init__(self):
        self.model = None
        self.class_map: dict[int, str] = {}
        self.conf = 0.25
        self.iou = 0.45
        self.imgsz = 640
        self.device = "cpu"

    def load(self, model_dir: Path, meta: dict) -> dict:
        import torch
        from ultralytics import YOLO

        weights = model_dir / meta.get("weights", "model.pt")
        if not weights.is_file():
            raise RpcError("FILE_NOT_FOUND", "모델 파일이 없습니다.", str(weights))
        self.class_map = {int(k): str(v) for k, v in (meta.get("class_map") or {}).items()}
        self.conf = float(meta.get("score_threshold", 0.25))
        self.iou = float(meta.get("iou_threshold", 0.45))
        size = meta.get("input_size") or [640, 640]
        self.imgsz = int(max(size)) if isinstance(size, (list, tuple)) else int(size)
        self.device = "cuda:0" if torch.cuda.is_available() else "cpu"

        self.model = YOLO(str(weights), task="detect")
        # 미리 1회 실행(warm-up): 첫 추론 지연을 로드 시간으로 옮긴다
        self.model.predict(np.zeros((self.imgsz, self.imgsz, 3), np.uint8), imgsz=self.imgsz, device=self.device, verbose=False)

        names = getattr(self.model, "names", {}) or {}
        if not self.class_map:  # meta에 없으면 모델 이름을 그대로 쓴다
            self.class_map = {int(k): str(v) for k, v in names.items()}
        return {
            "output_classes": sorted(set(self.class_map.values())),
            "can_infer": True,
            "reason": None,
            "device": "cuda" if self.device.startswith("cuda") else "cpu",
        }

    def infer(self, image_path: str, context: dict) -> list[dict]:
        return self._predict(read_bgr(image_path))

    def _predict(self, img: np.ndarray) -> list[dict]:
        res = self.model.predict(img, conf=self.conf, iou=self.iou, imgsz=self.imgsz, device=self.device, verbose=False)[0]
        out = []
        b = res.boxes
        if b is None or len(b) == 0:
            return out
        xyxy = b.xyxy.cpu().numpy()
        cls = b.cls.cpu().numpy().astype(int)
        score = b.conf.cpu().numpy()
        for (x1, y1, x2, y2), c, s in zip(xyxy, cls, score):
            key = self.class_map.get(int(c))
            if key is None:
                log.warning("class_map에 없는 출력 클래스 %d는 버림", c)
                continue
            out.append({"class_key": key, "x1": float(x1), "y1": float(y1), "x2": float(x2), "y2": float(y2), "score": float(s)})
        return out

    def close(self):
        self.model = None
