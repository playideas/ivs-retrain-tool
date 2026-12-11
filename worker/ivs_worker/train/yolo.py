"""YOLO 학습 (Ultralytics) — 정해진 조합(sweep)으로 학습해 Valid 지표가 가장 좋은 모델을 남긴다 (설계서 요구 #14)

- 조합은 프로파일 training.sweep의 batch × weight_decay. 화면에는 보이지 않는다(11.3).
- 진행은 전체 에포크로 보고한다: 조합이 여러 개면 (조합 번호 - 1) × epochs + 현재 에포크 / 조합 수 × epochs
- 고르는 기준: ultralytics trainer.best_fitness (검증 mAP 기반)
- 오프라인: 베이스 가중치는 동봉 폴더(weights_dir)에서 읽고, 그림 저장(plots)은 끈다(폰트 다운로드를 피함).
"""
import itertools
import logging
import shutil
import sys
from pathlib import Path

from .report import Reporter, TrainError

log = logging.getLogger("ivs_worker.train.yolo")


class _Stop(Exception):
    pass


def combos(training: dict) -> list[dict]:
    sw = training.get("sweep") or {}
    batches = sw.get("batch") or [16]
    wds = sw.get("weight_decay") or [0.0005]
    return [{"batch": int(b), "weight_decay": float(w)} for b, w in itertools.product(batches, wds)]


def _metrics(trainer) -> dict:
    m = getattr(trainer, "metrics", None) or {}
    return {k: round(float(v), 4) for k, v in m.items() if isinstance(v, (int, float))}


def keep_text_logging():
    """Keeps non-ASCII text (Korean paths) in Ultralytics log lines.

    원본 그대로: IVS.DATASET.BUILDER python/ivs_train/ultra.py

    On Windows Ultralytics passes every log line through emojis(), which
    drops all non-ASCII characters, so "D:/데이터/kfd" is printed as
    "D:/\\kfd". The replacement drops only what the output encoding cannot
    show (with UTF-8 output, as from the GUI, nothing).
    """
    import ultralytics.utils as utils

    def emojis(string=''):
        encoding = getattr(sys.stdout, 'encoding', None) or 'utf-8'
        return string.encode(encoding, 'ignore').decode(encoding, 'ignore')

    utils.emojis = emojis  # looked up by the log formatter at each call


def train(data_yaml: Path, job: dict, rep: Reporter, work: Path) -> dict:
    """돌려주는 값: {best: Path(best.pt), combo, fitness, metrics, combos: [...]}"""
    import torch
    from ultralytics import YOLO

    keep_text_logging()

    t = job["train"]
    tr = job.get("training") or {}
    base = Path(job["weights_dir"]) / t["base"]
    if not base.is_file():
        raise TrainError("WEIGHTS_MISSING", "학습 기본 가중치 파일이 없습니다.", str(base))
    epochs = int(t["epochs"])
    imgsz = int(tr.get("imgsz", 640))
    workers = int(tr.get("workers", 2))
    device = 0 if torch.cuda.is_available() else "cpu"
    cs = combos(tr)
    total = epochs * len(cs)
    runs = work / "runs"
    results = []
    for i, c in enumerate(cs):
        rep.check_stop()
        model = YOLO(str(base))

        def on_batch_end(trainer):
            if rep.stop_requested():
                raise _Stop()

        def on_fit_epoch_end(trainer, i=i):
            # 마지막 검증(best.pt)에서도 한 번 더 불리므로 epochs를 넘지 않게 한다
            rep.stage("train", epoch=i * epochs + min(int(trainer.epoch) + 1, epochs), epochs=total)

        model.add_callback("on_train_batch_end", on_batch_end)
        model.add_callback("on_fit_epoch_end", on_fit_epoch_end)
        rep.stage("train", epoch=i * epochs, epochs=total)
        log.info("조합 %d/%d %s", i + 1, len(cs), c)
        try:
            model.train(
                data=str(data_yaml), epochs=epochs, imgsz=imgsz, batch=c["batch"], weight_decay=c["weight_decay"],
                workers=workers, device=device, project=str(runs), name=f"combo{i + 1}", exist_ok=True,
                plots=False, verbose=False, seed=int((tr.get("split") or {}).get("seed", 0)),
            )
        except _Stop:
            rep.check_stop()
            raise
        trainer = model.trainer
        best = Path(trainer.best)
        if not best.is_file():
            raise TrainError("TRAIN_FAILED", "학습 결과 모델이 없습니다.", str(best))
        fitness = float(trainer.best_fitness or 0.0)
        results.append({**c, "fitness": round(fitness, 6), "metrics": _metrics(trainer), "best": best})
        log.info("조합 %d 결과 fitness %.4f %s", i + 1, fitness, results[-1]["metrics"])
        del model
        if torch.cuda.is_available():
            torch.cuda.empty_cache()
    pick = max(results, key=lambda r: r["fitness"])
    out = work / "best.pt"
    shutil.copy2(pick["best"], out)
    return {
        "best": out,
        "combo": {"batch": pick["batch"], "weight_decay": pick["weight_decay"]},
        "fitness": pick["fitness"],
        "metrics": pick["metrics"],
        "combos": [{k: v for k, v in r.items() if k != "best"} for r in results],
        "names": dict(YOLO(str(out)).names),
    }
