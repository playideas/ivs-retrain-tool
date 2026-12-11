"""학습 모드 진행 보고 (stdout JSON lines)와 중지 확인"""
import json
import os
import sys
import threading
from pathlib import Path


class TrainError(Exception):
    """작업자에게 보여 줄 수 있는 학습 실패 (message는 한국어)"""

    def __init__(self, code: str, message: str, detail: str = ""):
        super().__init__(message)
        self.code = code
        self.message = message
        self.detail = detail


class StopRequested(Exception):
    """output_dir\\STOP 파일이 생겼다"""


STOP_FILE = "STOP"


class Reporter:
    """stdout은 진행 보고 전용이다. 원래 stdout을 복제해 쓰고 fd 1(print 등)은 stderr로 돌린다."""

    def __init__(self, out=None):
        if out is None:
            fd = os.dup(1)
            os.dup2(2, 1)
            sys.stdout = sys.stderr
            out = os.fdopen(fd, "w", encoding="utf-8", newline="\n", buffering=1)
        self._out = out
        self._lock = threading.Lock()
        self.output_dir: str | None = None

    def send(self, **obj):
        text = json.dumps(obj, ensure_ascii=False, separators=(",", ":"))
        with self._lock:
            self._out.write(text + "\n")
            self._out.flush()

    def stage(self, stage: str, **extra):
        self.send(status="running", stage=stage, **extra)

    def stop_requested(self) -> bool:
        return bool(self.output_dir) and (Path(self.output_dir) / STOP_FILE).exists()

    def check_stop(self):
        if self.stop_requested():
            raise StopRequested()
