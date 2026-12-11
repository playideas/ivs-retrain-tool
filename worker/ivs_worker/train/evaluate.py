"""테스트 배치 평가 (설계 11.3 result.json, 설계서 16쪽 결과 화면용)

새 모델로 테스트 배치의 저장된 이미지를 추론해 이미지별 GT와 Pred를 남긴다.
- 추론 값은 원본 평가(IVS.DATASET.BUILDER python/ivs_train/yolo_eval.py)의 기본값을 따른다:
  --conf 0.001(지표 계산용 예측 하한), --iou 0.7(NMS), max_det 300(Ultralytics 기본).
  결과 화면은 이 결과에서 스코어로 거르고, TP/FP/FN은 원본처럼 센다(같은 클래스, IoU >= 0.5, 높은 점수부터 짝짓기).
- 셀찍힘 Fault는 라벨링 탭 추론과 같은 어댑터(CellFault)로 정답 셀 박스 바깥을 블러한 뒤 추론한다.
  셀 박스가 0개이거나 2개 이상인 이미지는 건너뛰고 사유를 남긴다.
- 이미지마다 개소를 남긴다(개소별 점수 산정은 미정 — 2026-12-10 안건).
"""
import logging
from pathlib import Path

from ..infer import make_adapter
from ..protocol import RpcError
from .report import Reporter

log = logging.getLogger("ivs_worker.train.evaluate")

EVAL_SCORE = 0.001  # yolo_eval.py --conf 기본값
EVAL_IOU = 0.7  # yolo_eval.py --iou 기본값


def read_gt(label: Path, classes: list[str], w: int, h: int) -> list[dict]:
    """YOLO 라벨 → 픽셀 박스 [{class_key, x1, y1, x2, y2}]"""
    out = []
    if not label.is_file():
        return out
    for ln in label.read_text(encoding="utf-8-sig").splitlines():
        v = ln.split()
        if len(v) != 5:
            continue
        try:
            c = int(v[0])
            cx, cy, bw, bh = (float(x) for x in v[1:])
        except ValueError:
            continue
        if not 0 <= c < len(classes):
            continue
        out.append({
            "class_key": classes[c],
            "x1": round((cx - bw / 2) * w, 2), "y1": round((cy - bh / 2) * h, 2),
            "x2": round((cx + bw / 2) * w, 2), "y2": round((cy + bh / 2) * h, 2),
        })
    return out


def evaluate(model_dir: Path, meta: dict, job: dict, rep: Reporter) -> list[dict]:
    items = [(b, im) for b in job["test_batches"] for im in b["images"]]
    rep.stage("evaluate", done=0, total=len(items))
    m = dict(meta, score_threshold=EVAL_SCORE, iou_threshold=EVAL_IOU)
    adapter = make_adapter(m)
    adapter.load(model_dir, m)
    out = []
    classes = job["classes"]
    try:
        for i, (b, im) in enumerate(items):
            rep.check_stop()
            img = Path(b["images_dir"]) / im["file"]
            w, h = int(im["width"]), int(im["height"])
            gt = read_gt(Path(b["labels_dir"]) / f"{Path(im['file']).stem}.txt", classes, w, h)
            row = {"batch": b["name"], "site": b.get("site"), "file": im["file"], "width": w, "height": h, "gt": gt, "pred": [], "skipped": None}
            try:
                pred = adapter.infer(str(img), {"boxes": gt})
                row["pred"] = [{**p, **{k: round(p[k], 2) for k in ("x1", "y1", "x2", "y2")}, "score": round(p["score"], 4)} for p in pred]
            except RpcError as e:
                row["skipped"] = e.message_ko
            out.append(row)
            rep.stage("evaluate", done=i + 1, total=len(items))
    finally:
        close = getattr(adapter, "close", None)
        if close:
            close()
    return out
