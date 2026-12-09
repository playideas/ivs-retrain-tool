"""소팅머신 팔레트 AD(PalletAD) 초도 모델: Pilab EfficientAD 레포 코드를 그대로 실행한다 (2026-12-09 사용자 결정)

입력은 IVS.DATASET.BUILDER(sm_dataset_build)의 pallet_ad/ 출력 (images/ + labels/, 빌더 클래스 순서
0 Base, 1 Pallet, 2 Blocked, 3 OK, 4 NG, 5 Dirty). 팔레트 박스를 frame_h/36 px 마진으로 잘라
Base·Pallet = OK, Dirty = NG 로 쓴다.

순서 (모두 EfficientAD 레포의 모듈, cwd = 레포)
  1. python -m efficientad.prepare_dataset <config>  → train/ eval/ fo_sources.txt
  2. python -m efficientad.train <config>            → checkpoints/model_final.pth (threshold 포함), metrics.json
  3. models/sorting/<id>/ 에 model_final.pth, metrics.json, config.resolved.yaml, meta.json 등록

예 (레포 루트):
  .venv-train\\Scripts\\python.exe scripts\\train\\efficientad_initial.py --efficientad <EfficientAD-main> ^
      --pallet-ad <work>\\sm_datasets\\pallet_ad --work <작업 폴더> --steps 2000
세부 값(steps, image_size 등)은 프로젝트 담당자가 정한다. 여기 값은 파이프라인 검증용.
"""
import argparse
import datetime as dt
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]

# 빌더(sm_dataset_build) 클래스 id
OK_CLASSES = [0, 1]   # Base, Pallet
NG_CLASSES = [5]      # Dirty

CONFIG = """paths:
  src: {src}
  dataset: {dataset}
  run: {run}
common:
  device: cuda
prepare:
  src: ${{paths.src}}
  dst: ${{paths.dataset}}
  eval_ok_ratio: 0.15
  seed: 42
  mode: copy
  src_type: frames
  ok_classes: {ok}
  ng_classes: {ng}
  class_names: {{5: dirty}}
  frame_size: [{fw}, {fh}]
  crop_margin: {margin}
train:
  train_dir: ${{paths.dataset}}/train
  eval_dir: ${{paths.dataset}}/eval
  fo_sources: ${{paths.dataset}}/fo_sources.txt
  output_dir: ${{paths.run}}
  image_size: {imgsz}
  model_size: small
  train_steps: {steps}
  spp: false
  device: ${{common.device}}
  num_workers: 0
  log_interval: 100
  ckpt_interval: {steps}
  eval_interval: 0
"""


def run(cmd, cwd):
    print("+", " ".join(map(str, cmd)), flush=True)
    env = dict(os.environ, PYTHONPATH=str(cwd), PYTHONUTF8="1")
    subprocess.run(list(map(str, cmd)), cwd=cwd, env=env, check=True)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--efficientad", required=True, type=Path, help="EfficientAD 레포 루트")
    ap.add_argument("--pallet-ad", required=True, type=Path, help="sm_dataset_build 의 pallet_ad/ 폴더")
    ap.add_argument("--work", required=True, type=Path)
    ap.add_argument("--steps", type=int, default=2000)
    ap.add_argument("--imgsz", type=int, default=256)
    ap.add_argument("--frame-size", default="1280x720")
    args = ap.parse_args()

    fw, fh = map(int, args.frame_size.lower().split("x"))
    work = args.work.resolve()
    dataset, run_dir = work / "dataset", work / "run"
    for d in (dataset, run_dir):
        if d.exists():
            shutil.rmtree(d)
    work.mkdir(parents=True, exist_ok=True)
    cfg = work / "palletad.yaml"
    cfg.write_text(CONFIG.format(
        src=args.pallet_ad.resolve().as_posix(), dataset=dataset.as_posix(), run=run_dir.as_posix(),
        ok=OK_CLASSES, ng=NG_CLASSES, fw=fw, fh=fh, margin=fh // 36,  # 빌더 크롭 마진과 같게
        imgsz=args.imgsz, steps=args.steps), encoding="utf-8")

    repo = args.efficientad.resolve()
    run([sys.executable, "-m", "efficientad.prepare_dataset", cfg], repo)
    run([sys.executable, "-m", "efficientad.train", cfg], repo)

    metrics = json.loads((run_dir / "metrics.json").read_text(encoding="utf-8"))
    ts = dt.datetime.now().strftime("%Y%m%d_%H%M%S")
    mid = f"sorting_palletad_{ts}"
    out = REPO / "models" / "sorting" / mid
    out.mkdir(parents=True)
    shutil.copy2(run_dir / "checkpoints" / "model_final.pth", out / "model_final.pth")
    shutil.copy2(run_dir / "metrics.json", out / "metrics.json")
    for name in ("config.resolved.yaml", "split.json"):
        if (run_dir / name).is_file():
            shutil.copy2(run_dir / name, out / name)
    meta = {
        "id": mid,
        "tool": "sorting",
        "model_key": "PalletAD",
        "label": "팔레트 AD (EfficientAD)",
        "trained_at": dt.datetime.now().isoformat(timespec="seconds"),
        "source": "bundled",
        "description": "가짜 데이터셋 초도 모델 (EfficientAD)",
        "weights": "model_final.pth",
        "format": "efficientad",
        "input_size": [args.imgsz, args.imgsz],
        "class_map": {"0": "OK", "1": "NG"},
        "train_batches": [],
        "train": {"source": "IVS.DATASET.BUILDER pallet_ad", "ok_classes": ["Base", "Pallet"],
                  "ng_classes": ["Dirty"], "crop_margin_px": fh // 36, "frame_size": [fw, fh],
                  "image_size": args.imgsz, "model_size": "small", "train_steps": args.steps},
        "val_metrics": metrics,
    }
    (out / "meta.json").write_text(json.dumps(meta, ensure_ascii=False, indent=2), encoding="utf-8")
    print("registered", out)


if __name__ == "__main__":
    main()
