"""셀찍힘 학습 파이프라인 (설계서 21쪽 부록 A)

| 모델 | pipeline | 입력 | 라벨 |
|---|---|---|---|
| 셀 검출 (CellKFD) | cell_od | 원본 전체 | 셀 |
| 개소별 Fault | cell_fault | 셀 바깥 블러 | 찍힘 |

순서: 빌더 입력 만들기 → cd_dataset_build → YOLO 학습(sweep) → 모델 폴더(11.2 형식) → 테스트 배치 평가
→ result.json → 모델 저장소(.internal\\models) 등록
"""
import datetime as dt
import json
import logging
import shutil
from pathlib import Path

from . import builder, evaluate, yolo
from .report import Reporter, TrainError

log = logging.getLogger("ivs_worker.train.cell")

# 빌더 클래스 이름 → 프로파일 key (data.yaml names)
BUILDER_TO_PROFILE = {"Cell": "cell", "Fault": "dent"}


def class_map(names: dict) -> dict[str, str]:
    out = {}
    for k, v in names.items():
        key = BUILDER_TO_PROFILE.get(str(v))
        if key:
            out[str(k)] = key
    if not out:
        raise TrainError("TRAIN_FAILED", "학습한 모델의 클래스를 이 도구의 클래스와 맞출 수 없습니다.", str(names))
    return out


def _batch_info(b: dict) -> dict:
    return {"name": b["name"], "source_folder": b.get("source_folder") or "", "site": b.get("site") or "", "images": len(b.get("images") or [])}


def make_meta(job: dict, res: dict, model_id: str, now: dt.datetime) -> dict:
    t = job["train"]
    tr = job.get("training") or {}
    imgsz = int(tr.get("imgsz", 640))
    sites = job.get("sites") or []
    meta = {
        "id": model_id,
        "tool": job["tool"],
        "model_key": job["model_key"],
        "label": job.get("model_label") or job["model_key"],
        "trained_at": now.isoformat(),
        "source": "trained",
        "description": "개소: " + ", ".join(sites) if sites else "재학습 모델",
        "weights": "model.pt",
        "format": "ultralytics",
        "base": Path(t["base"]).stem,
        "input_size": [imgsz, imgsz],
        "class_map": class_map(res["names"]),
        "score_threshold": 0.25,
        "iou_threshold": 0.45,
        "train_batches": [b["name"] for b in job["trainval_batches"]],
        "test_batches": [b["name"] for b in job["test_batches"]],
        # 모델 정보 보기(라벨링 탭): 배치별 원본 폴더·개소·학습에 쓴 이미지 수
        "train_data": {
            "trainval": [_batch_info(b) for b in job["trainval_batches"]],
            "test": [_batch_info(b) for b in job["test_batches"]],
        },
        "train_sites": sites,
        "sweep": {"picked": res["combo"], "combos": res["combos"]},
        "val_metrics": res["metrics"],
        "run_id": job.get("run_id"),
    }
    if job.get("model_site"):
        meta["site"] = job["model_site"]
    if t["pipeline"] == "cell_fault":
        blur = tr.get("faultBlur") or {}
        meta["adapter"] = "CellFault"
        meta["preprocess"] = {"ksize": int(blur.get("ksize", 31)), "margin": list(blur.get("margin") or [0, 0]), "cell_class": "cell"}
    return meta


def register(model_dir: Path, models_dir: Path, model_id: str) -> Path:
    """모델 저장소에 넣는다. 다 복사한 뒤 이름을 바꿔 반쯤 쓰인 폴더가 목록에 보이지 않게 한다."""
    models_dir.mkdir(parents=True, exist_ok=True)
    dst = models_dir / model_id
    tmp = models_dir / f".tmp_{model_id}"
    if tmp.exists():
        shutil.rmtree(tmp)
    shutil.copytree(model_dir, tmp)
    tmp.rename(dst)
    return dst


def write_json(path: Path, obj):
    tmp = path.with_suffix(path.suffix + ".tmp")
    tmp.write_text(json.dumps(obj, ensure_ascii=False, indent=1), encoding="utf-8")
    tmp.replace(path)


def run(job: dict, rep: Reporter) -> str:
    out_dir = Path(job["output_dir"])
    work = out_dir / "work"
    work.mkdir(parents=True, exist_ok=True)
    started = dt.datetime.now().replace(microsecond=0)

    rep.stage("prepare")
    data_yaml = builder.build(job, rep, work)

    res = yolo.train(data_yaml, job, rep, work)

    now = dt.datetime.now().replace(microsecond=0)
    model_id = f"{job['tool']}_{job['model_key'].lower()}_{now:%Y%m%d_%H%M%S}"
    model_dir = out_dir / "model"
    if model_dir.exists():
        shutil.rmtree(model_dir)
    model_dir.mkdir()
    shutil.copy2(res["best"], model_dir / "model.pt")
    meta = make_meta(job, res, model_id, now)
    write_json(model_dir / "meta.json", meta)

    images = evaluate.evaluate(model_dir, meta, job, rep)
    rep.check_stop()

    result = {
        "run_id": job.get("run_id"),
        "tool": job["tool"],
        "model_key": job["model_key"],
        "model_label": meta["label"],
        "model_id": model_id,
        "best_model": str(model_dir / "model.pt"),
        "started_at": started.isoformat(),
        "finished_at": dt.datetime.now().replace(microsecond=0).isoformat(),
        "sites": job.get("sites") or [],
        "trainval": {"batches": meta["train_batches"], "images": sum(len(b["images"]) for b in job["trainval_batches"])},
        "test": {"batches": meta["test_batches"], "images": len(images)},
        "eval_classes": sorted(set(meta["class_map"].values())),
        "pred_params": {"score": evaluate.EVAL_SCORE, "iou": evaluate.EVAL_IOU},
        "default_thresholds": {"score": meta["score_threshold"], "iou": meta["iou_threshold"]},
        "sweep": meta["sweep"],
        "val_metrics": meta["val_metrics"],
        "images": images,
    }
    write_json(out_dir / "result.json", result)
    register(model_dir, Path(job["models_dir"]), model_id)
    log.info("학습 완료: %s", model_id)
    return model_id
