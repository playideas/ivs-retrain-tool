"""IVS 재학습 툴 Python worker (설계 10장)

구조 (취소가 실제로 전달되도록):
- 읽기 스레드(메인): stdin을 읽기만 한다. 요청을 작업 큐에 넣고, job.cancel은 바로 처리한다.
- 실행 스레드 1개: 큐의 요청을 순서대로 처리한다.
"""
import logging
import platform
import queue
import sys
import threading
import traceback

from . import __version__
from .protocol import Channel, RpcError
from .infer import ModelHost
from . import warp

log = logging.getLogger("ivs_worker")


class Job:
    def __init__(self, req_id, method, params):
        self.id = req_id
        self.method = method
        self.params = params
        self.cancelled = threading.Event()


class Worker:
    def __init__(self, ch: Channel):
        self.ch = ch
        self.jobs: "queue.Queue[Job | None]" = queue.Queue()
        self.active: dict = {}
        self.active_lock = threading.Lock()
        self.models = ModelHost()
        self.handlers = {
            "system.info": self.system_info,
            "model.load": lambda job: self.models.load(job.params),
            "model.infer": lambda job: self.models.infer(job.params),
            "model.unload": lambda job: self.models.unload(),
            "warp.preview": lambda job: warp.preview(job.params),
            "warp.apply_batch": lambda job: warp.apply_batch(
                job.params, job, lambda **d: self.ch.event(job.id, "progress", **d)
            ),
        }

    # ---------------------------------------------------------------- 메서드
    def system_info(self, job):
        info = {"version": __version__, "python": platform.python_version(), "torch": None, "cuda": False, "device": "cpu"}
        try:
            import torch

            info["torch"] = torch.__version__
            info["cuda"] = bool(torch.cuda.is_available())
            info["device"] = "cuda" if info["cuda"] else "cpu"
            if info["cuda"]:
                info["gpu"] = torch.cuda.get_device_name(0)
        except Exception as e:  # torch가 없어도 worker는 뜬다(추론만 불가)
            log.warning("torch를 불러오지 못했습니다: %s", e)
        return info

    # ---------------------------------------------------------------- 루프
    def run_executor(self):
        while True:
            job = self.jobs.get()
            if job is None:
                return
            try:
                if job.cancelled.is_set():
                    raise RpcError("CANCELLED", "취소되었습니다.")
                handler = self.handlers.get(job.method)
                if handler is None:
                    raise RpcError("INVALID_PARAMS", "알 수 없는 요청입니다.", job.method)
                self.ch.result(job.id, handler(job))
            except RpcError as e:
                self.ch.error(job.id, e.code, e.message_ko, e.detail)
            except Exception as e:
                log.error("요청 처리 실패 %s\n%s", job.method, traceback.format_exc())
                self.ch.error(job.id, "INTERNAL", "worker 내부 오류가 발생했습니다.", f"{type(e).__name__}: {e}")
            finally:
                with self.active_lock:
                    self.active.pop(job.id, None)

    def run(self):
        import json

        executor = threading.Thread(target=self.run_executor, name="executor")
        executor.start()
        for line in self.ch.lines():
            try:
                req = json.loads(line)
                req_id = req.get("id")
                method = req.get("method")
                params = req.get("params") or {}
            except Exception:
                log.error("잘못된 요청 줄: %r", line[:200])
                continue
            if method == "job.cancel":
                target = params.get("target_id")
                with self.active_lock:
                    job = self.active.get(target)
                if job is not None:
                    job.cancelled.set()
                self.ch.result(req_id, {"cancelled": job is not None})
                continue
            job = Job(req_id, method, params)
            with self.active_lock:
                self.active[req_id] = job
            self.jobs.put(job)
        # stdin이 닫히면(앱 종료) 남은 요청을 마치고 끝낸다
        self.jobs.put(None)
        executor.join()


def main():
    logging.basicConfig(
        stream=sys.stderr,
        level=logging.INFO,
        format="%(asctime)s %(levelname)s %(name)s: %(message)s",
    )
    ch = Channel()
    log.info("worker 시작 (python %s)", platform.python_version())
    Worker(ch).run()
    log.info("worker 종료")


if __name__ == "__main__":
    main()
