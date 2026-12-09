"""소팅머신 셀 AD(CellAD) 초도 모델: Pilab DeepSAD 레포 코드를 그대로 실행한다 (2026-12-09 사용자 결정)

순서 (모두 DeepSAD 레포의 스크립트)
  1. 프레임 + YOLO 라벨을 <work>/frames/{images,labels}로 모은다 (여기서 하는 일은 이것뿐)
  2. src/tools/prepare_okng.py <config>  → OK/NG 셀 크롭 (train/val)
  3. src/main.py <config>                 → model.tar, okng_model.json(threshold)
  4. models/sorting/<id>/ 에 model.tar, okng_model.json, config.resolved.yaml, meta.json 등록

예 (레포 루트):
  .venv-train\\Scripts\\python.exe scripts\\train\\deepsad_initial.py --deepsad <DeepSAD-main> ^
      --data fake_ivs_dataset\\fake_ivs_dataset --work <작업 폴더>
"""
import argparse
import csv
import datetime as dt
import json
import shutil
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]


def stage_frames(data: Path, frames: Path) -> int:
    """split csv의 소팅 train/valid 프레임을 YOLO 표준 배치로 모은다. val 분할은 prepare_okng가 다시 한다."""
    if frames.exists():
        shutil.rmtree(frames)
    (frames / "images").mkdir(parents=True)
    (frames / "labels").mkdir(parents=True)
    n = 0
    with open(data / "_meta" / "split_train_valid_test.csv", encoding="utf-8-sig") as f:
        for r in csv.DictReader(f):
            if r["tool"] != "sorting" or r["split"] not in ("train", "valid"):
                continue
            src = data / r["folder"] / r["file"]
            stem = f"{Path(r['folder']).name}__{src.stem}"
            shutil.copy2(src, frames / "images" / f"{stem}{src.suffix}")
            txt = src.with_suffix(".txt")
            shutil.copy2(txt, frames / "labels" / f"{stem}.txt") if txt.is_file() else (frames / "labels" / f"{stem}.txt").write_text("")
            n += 1
    return n


CONFIG = """paths:
  src: {frames}
  data: {crops}
  run: {run}
common:
  seed: 0
  device: cuda
  batch_size: {batch}
  num_workers: 0
prepare:
  src: ${{paths.src}}
  dst: ${{paths.data}}
  ok_classes: [{ok}]
  ng_classes: [{ng}]
  margin_ratio: {margin}
  split: true
  val_ratio: 0.2
  seed: ${{common.seed}}
experiment:
  dataset_name: okng
  net_name: okng_resnet18
  xp_path: ${{paths.run}}
  data_path: ${{paths.data}}
  device: ${{common.device}}
  seed: ${{common.seed}}
  n_jobs_dataloader: ${{common.num_workers}}
data:
  input_size: [{ih}, {iw}]
  balanced_sampling: true
network:
  rep_dim: 128
  freeze_until: layer2
  backbone_weights: imagenet
train:
  eta: 1.0
  optimizer_name: adam
  lr: 0.0001
  n_epochs: {epochs}
  lr_milestone: [{milestone}]
  batch_size: ${{common.batch_size}}
  weight_decay: 0.5e-6
  save_checkpoints: true
  final_model: best
  vflip_prob: 0.5
pretrain:
  enabled: false
threshold:
  mode: best_f1
"""


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--deepsad", required=True, type=Path, help="DeepSAD 레포 루트")
    ap.add_argument("--data", required=True, type=Path)
    ap.add_argument("--work", required=True, type=Path)
    ap.add_argument("--epochs", type=int, default=30)
    ap.add_argument("--batch", type=int, default=64)
    ap.add_argument("--input-size", type=int, nargs=2, default=[384, 96], metavar=("H", "W"))
    ap.add_argument("--margin", default="0.15")
    a = ap.parse_args()

    prof = json.loads((REPO / "profiles" / "sorting.json").read_text(encoding="utf-8"))
    keys = [c["key"] for c in prof["classes"]]
    work = a.work.resolve()
    frames, crops, run = work / "frames", work / "crops", work / "run"
    for d in (crops, run):
        if d.exists():
            shutil.rmtree(d)
    print(f"프레임 {stage_frames(a.data, frames)}장")
    cfg = work / "deepsad_config.yaml"
    cfg.write_text(
        CONFIG.format(frames=frames.as_posix(), crops=crops.as_posix(), run=run.as_posix(), batch=a.batch,
                      ok=keys.index("OK"), ng=keys.index("NG"), margin=a.margin, ih=a.input_size[0], iw=a.input_size[1],
                      epochs=a.epochs, milestone=max(1, int(a.epochs * 0.6))),
        encoding="utf-8",
    )
    repo = a.deepsad.resolve()
    for script in ("src/tools/prepare_okng.py", "src/main.py"):
        print(f"$ {script}", flush=True)
        subprocess.run([sys.executable, str(repo / script), str(cfg)], cwd=repo, check=True)

    now = dt.datetime.now().replace(microsecond=0)
    model_id = f"sorting_cellad_{now:%Y%m%d_%H%M%S}"
    out = REPO / "models" / "sorting" / model_id
    out.mkdir(parents=True)
    for f in ("model.tar", "okng_model.json", "okng_metrics.json", "config.resolved.yaml"):
        if (run / f).is_file():
            shutil.copy2(run / f, out / f)
    metrics = json.loads((run / "okng_metrics.json").read_text(encoding="utf-8")) if (run / "okng_metrics.json").is_file() else {}
    meta = {
        "id": model_id,
        "tool": "sorting",
        "model_key": "CellAD",
        "label": "셀 AD (셀 이상 판정)",
        "trained_at": now.isoformat(),
        "source": "bundled",
        "description": "가짜 데이터셋 초도 모델 (DeepSAD)",
        "weights": "model.tar",
        "format": "deepsad",
        "input_size": a.input_size,
        "class_map": {"0": "OK", "1": "NG"},
        "train_batches": [],
        "val_metrics": metrics,
    }
    (out / "meta.json").write_text(json.dumps(meta, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"모델 등록: {out}")


if __name__ == "__main__":
    main()
