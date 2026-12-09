"""초도 라벨링 추론 (설계 11.2)

어댑터 고르기: meta.json의 adapter(없으면 model_key)로 `infer/<이름>.py`를 찾는다.
없으면 format에 맞는 기본 어댑터를 쓴다(ultralytics → UltralyticsAdapter).
판정 전용 모델(format deepsad·efficientad)은 박스를 만들지 않으므로 로드만 하고 추론은 막는다(설계 11.2).

어댑터 공통 인터페이스
- load(model_dir: Path, meta: dict) -> dict  (output_classes, can_infer, reason, device)
- infer(image_path: str, context: dict) -> list[{class_key, x1, y1, x2, y2, score}]  (배치 이미지 픽셀 좌표)
"""
import importlib
import json
import logging
import time
from pathlib import Path

from ..protocol import RpcError

log = logging.getLogger("ivs_worker.infer")


def read_meta(model_dir: Path) -> dict:
    p = model_dir / "meta.json"
    if not p.is_file():
        raise RpcError("FILE_NOT_FOUND", "모델 정보(meta.json)가 없습니다.", str(p))
    try:
        return json.loads(p.read_text(encoding="utf-8-sig"))
    except Exception as e:
        raise RpcError("MODEL_LOAD_FAILED", "모델 정보(meta.json)를 읽을 수 없습니다.", str(e))


def make_adapter(meta: dict):
    fmt = meta.get("format", "ultralytics")
    if fmt in JUDGE_FORMATS:
        return JudgeOnlyAdapter()
    key = str(meta.get("adapter") or meta.get("model_key") or "")
    if key.isidentifier():
        try:
            mod = importlib.import_module(f".{key}", __name__)
            return mod.Adapter()
        except ModuleNotFoundError as e:
            if e.name != f"{__name__}.{key}":
                raise
    if fmt == "ultralytics":
        from .ultralytics_adapter import UltralyticsAdapter

        return UltralyticsAdapter()
    raise RpcError("MODEL_LOAD_FAILED", "지원하지 않는 모델 형식입니다.", f"format={fmt}, model_key={key}")


JUDGE_FORMATS = ("deepsad", "efficientad")


class JudgeOnlyAdapter:
    """셀 AD·팔레트 AD: 박스를 만들지 않는 판정 모델 → 추론 버튼 비활성 (11.2 [TBD])"""

    def load(self, model_dir: Path, meta: dict) -> dict:
        w = model_dir / meta.get("weights", "")
        if not w.is_file():
            raise RpcError("FILE_NOT_FOUND", "모델 파일이 없습니다.", str(w))
        return {
            "output_classes": sorted(set((meta.get("class_map") or {}).values())),
            "can_infer": False,
            "reason": "판정 전용 모델은 초도 라벨링에 쓸 수 없습니다.",
            "device": "cpu",
        }

    def infer(self, image_path: str, context: dict) -> list[dict]:
        raise RpcError("INFER_FAILED", "판정 전용 모델은 초도 라벨링에 쓸 수 없습니다.")


class ModelHost:
    """한 번에 모델 하나만 올린다. 새로 로드하면 이전 모델은 해제한다."""

    def __init__(self):
        self.adapter = None
        self.meta = None

    def load(self, params: dict) -> dict:
        model_dir = params.get("model_dir")
        if not model_dir:
            raise RpcError("INVALID_PARAMS", "모델 경로가 없습니다.")
        model_dir = Path(model_dir)
        meta = read_meta(model_dir)
        self.unload()
        t0 = time.perf_counter()
        adapter = make_adapter(meta)
        try:
            info = adapter.load(model_dir, meta)
        except RpcError:
            raise
        except Exception as e:
            log.exception("모델 로드 실패")
            raise RpcError("MODEL_LOAD_FAILED", "모델을 불러오지 못했습니다.", f"{type(e).__name__}: {e}")
        self.adapter, self.meta = adapter, meta
        log.info("모델 로드 %s (%.0f ms, %s)", meta.get("id"), (time.perf_counter() - t0) * 1000, info.get("device"))
        return {"model_key": meta.get("model_key", ""), **info}

    def infer(self, params: dict) -> dict:
        if self.adapter is None:
            raise RpcError("MODEL_NOT_LOADED", "모델을 먼저 선택하세요.")
        image_path = params.get("image_path")
        if not image_path:
            raise RpcError("INVALID_PARAMS", "이미지 경로가 없습니다.")
        if not Path(image_path).is_file():
            raise RpcError("FILE_NOT_FOUND", "이미지 파일이 없습니다.", image_path)
        t0 = time.perf_counter()
        try:
            boxes = self.adapter.infer(image_path, params.get("context") or {})
        except RpcError:
            raise
        except Exception as e:
            log.exception("추론 실패")
            raise RpcError("INFER_FAILED", "추론에 실패했습니다.", f"{type(e).__name__}: {e}")
        return {"boxes": boxes, "elapsed_ms": round((time.perf_counter() - t0) * 1000)}

    def unload(self) -> dict:
        had = self.adapter is not None
        if had:
            close = getattr(self.adapter, "close", None)
            if close:
                close()
            self.adapter = self.meta = None
            try:
                import gc

                import torch

                gc.collect()
                if torch.cuda.is_available():
                    torch.cuda.empty_cache()
            except Exception:
                pass
        return {"unloaded": had}
