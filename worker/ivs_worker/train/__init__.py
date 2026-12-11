"""학습 모드 (설계 11.3): `ivs_worker --train`

Rust가 별도 프로세스로 띄운다. 상주 worker(JSON-RPC)와 같은 실행 파일이다.
- 입력: stdin 첫 줄의 job JSON (경로는 명령줄 인자로 넘기지 않는다)
- 진행 보고: stdout JSON lines
    {"status": "running", "stage": "prepare"}
    {"status": "running", "stage": "train", "epoch": 3, "epochs": 30}
    {"status": "running", "stage": "evaluate", "done": 5, "total": 40}
    {"status": "done", "model_id": "..."}
    {"status": "failed", "code": "...", "message": "...", "detail": "..."}
    {"status": "stopped"}
  라이브러리 출력은 stderr로 돌린다(Rust가 로그에 남긴다).
- 중지: output_dir\\STOP 파일이 생기면 가능한 빨리 멈추고 "stopped"로 끝낸다.
- 결과: output_dir\\result.json, 학습한 모델은 models_dir\\<model_id>\\ (11.2 형식, source "trained")
"""
import json
import logging
import sys
import traceback

from .report import Reporter, StopRequested, TrainError

log = logging.getLogger("ivs_worker.train")


def _read_job() -> dict:
    raw = sys.stdin.buffer.readline()
    if not raw.strip():
        raise TrainError("INVALID_JOB", "학습 작업 정보가 없습니다.")
    try:
        return json.loads(raw.decode("utf-8"))
    except Exception as e:
        raise TrainError("INVALID_JOB", "학습 작업 정보를 읽을 수 없습니다.", str(e))


def main() -> int:
    logging.basicConfig(stream=sys.stderr, level=logging.INFO, format="%(asctime)s %(levelname)s %(name)s: %(message)s")
    rep = Reporter()
    try:
        job = _read_job()
        rep.output_dir = job.get("output_dir")
        log.info("학습 시작: %s (%s)", job.get("model_key"), job.get("train", {}).get("pipeline"))
        from .cell import run as run_cell

        pipeline = (job.get("train") or {}).get("pipeline")
        if pipeline not in ("cell_od", "cell_fault"):
            raise TrainError("INVALID_JOB", "학습할 수 없는 모델입니다.", f"pipeline={pipeline}")
        model_id = run_cell(job, rep)
        rep.send(status="done", model_id=model_id)
        return 0
    except StopRequested:
        log.info("학습 중지")
        rep.send(status="stopped")
        return 0
    except TrainError as e:
        log.error("학습 실패 [%s] %s %s", e.code, e.message, e.detail)
        rep.send(status="failed", code=e.code, message=e.message, detail=e.detail)
        return 1
    except Exception as e:
        log.error("학습 실패\n%s", traceback.format_exc())
        rep.send(status="failed", code="INTERNAL", message="학습 중 오류가 발생했습니다.", detail=f"{type(e).__name__}: {e}")
        return 1
    finally:
        sys.stderr.flush()
