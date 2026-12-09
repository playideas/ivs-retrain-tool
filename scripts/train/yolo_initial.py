"""초도 라벨링용 YOLO 모델 학습 (Ultralytics YOLOv8) → models/<tool>/<id>/ 에 설계 11.2 형식으로 등록

데이터는 IVS.DATASET.BUILDER 결과(data.yaml)를 그대로 쓴다 (scripts/train/build_datasets.py).

| 모델 | 데이터 | 베이스 | class_map (모델 출력 → 프로파일 key) | 어댑터 |
|---|---|---|---|---|
| 셀찍힘 CellKFD | cd_datasets/cell_od | yolov8m | 0 Cell → cell | 기본 |
| 셀찍힘 Fault_<개소> | cd_datasets/fault_od/<개소> | yolov8s | 0 Fault → dent | CellFault (셀 바깥 블러) |
| 소팅 KFD | sm_datasets/kfd | yolov8s | 0 Pallet → Pallet, 1 Blocked → Blocked | 기본 |
| 소팅 CellOD | sm_datasets/cell_od | yolov8s | 0 Cell → OK [TBD] | SortingCellOD (팔레트 크롭) |

예 (레포 루트):
  .venv-train\\Scripts\\python.exe scripts\\train\\yolo_initial.py --tool cell --model-key CellKFD --label "셀 검출 (KFD)" ^
      --base yolov8m.pt --data-yaml <work>\\cd_datasets\\cell_od\\data.yaml --class-map "{\\"0\\": \\"cell\\"}" --work <work>
"""
import argparse
import datetime as dt
import json
import shutil
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--tool", required=True, choices=["cell", "sorting"])
    ap.add_argument("--model-key", required=True)
    ap.add_argument("--label", required=True)
    ap.add_argument("--base", required=True, help="yolov8s.pt | yolov8m.pt")
    ap.add_argument("--data-yaml", required=True, type=Path, help="빌더가 만든 data.yaml")
    ap.add_argument("--class-map", required=True, help='모델 출력 번호 → 프로파일 클래스 key JSON')
    ap.add_argument("--adapter", default=None, help="worker 어댑터 (CellFault | SortingCellOD)")
    ap.add_argument("--preprocess", default=None, help="meta.json preprocess JSON (빌더에 준 값)")
    ap.add_argument("--site", default=None)
    ap.add_argument("--work", required=True, type=Path)
    ap.add_argument("--epochs", type=int, default=40)
    ap.add_argument("--imgsz", type=int, default=640)
    ap.add_argument("--batch", type=int, default=16)
    ap.add_argument("--description", default="가짜 데이터셋 초도 모델")
    a = ap.parse_args()

    prof = json.loads((REPO / "profiles" / f"{a.tool}.json").read_text(encoding="utf-8"))
    keys = [c["key"] for c in prof["classes"]]
    class_map = json.loads(a.class_map)
    for v in class_map.values():
        if v not in keys:
            sys.exit(f"프로파일에 없는 클래스: {v}")

    from ultralytics import YOLO

    work = a.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    name = a.model_key.lower()
    model = YOLO(a.base)
    model.train(data=str(a.data_yaml.resolve()), epochs=a.epochs, imgsz=a.imgsz, batch=a.batch, workers=2,
                project=str(work / "runs"), name=name, exist_ok=True, plots=True)
    best = Path(model.trainer.best)
    metrics = getattr(model.trainer, "metrics", {}) or {}

    now = dt.datetime.now().replace(microsecond=0)
    model_id = f"{a.tool}_{name}_{now:%Y%m%d_%H%M%S}"
    out = REPO / "models" / a.tool / model_id
    out.mkdir(parents=True)
    shutil.copy2(best, out / "model.pt")
    meta = {
        "id": model_id,
        "tool": a.tool,
        "model_key": a.model_key,
        "label": a.label,
        "trained_at": now.isoformat(),
        "source": "bundled",
        "description": a.description,
        "weights": "model.pt",
        "format": "ultralytics",
        "base": Path(a.base).stem,
        "input_size": [a.imgsz, a.imgsz],
        "class_map": class_map,
        "score_threshold": 0.25,
        "iou_threshold": 0.45,
        "train_batches": [],
        "val_metrics": {k: round(float(v), 4) for k, v in metrics.items() if isinstance(v, (int, float))},
    }
    if a.site:
        meta["site"] = a.site
    if a.adapter:
        meta["adapter"] = a.adapter
    if a.preprocess:
        meta["preprocess"] = json.loads(a.preprocess)
    (out / "meta.json").write_text(json.dumps(meta, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"모델 등록: {out}")
    print(json.dumps(meta["val_metrics"], ensure_ascii=False))


if __name__ == "__main__":
    main()
