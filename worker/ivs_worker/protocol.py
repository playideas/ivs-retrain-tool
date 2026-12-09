"""stdin/stdout 줄 단위 JSON-RPC (설계 10장)

- 요청: {"id", "method", "params"}
- 응답: {"id", "result"} | {"id", "error": {"code", "message_ko", "detail"}}
- 진행 이벤트: {"event", "id", ...}

stdout은 프로토콜 전용이다. 라이브러리가 print로 stdout을 더럽히지 않도록
시작할 때 원래 stdout 파일 기술자를 복제해 프로토콜용으로 쓰고, fd 1은 stderr로 돌린다.
"""
import json
import os
import sys
import threading


class RpcError(Exception):
    def __init__(self, code: str, message_ko: str, detail: str = ""):
        super().__init__(message_ko)
        self.code = code
        self.message_ko = message_ko
        self.detail = detail


class Channel:
    def __init__(self):
        proto_fd = os.dup(1)
        os.dup2(2, 1)  # 이후 fd 1(print 등)은 stderr로 간다
        sys.stdout = sys.stderr
        self._out = os.fdopen(proto_fd, "w", encoding="utf-8", newline="\n", buffering=1)
        self._lock = threading.Lock()
        # stdin도 복제해서 쓰고 표준 입력 자리는 NUL로 바꾼다.
        # Windows에서 한 스레드가 표준 입력 파이프를 읽으며 대기하는 동안 다른 스레드의 DLL 초기화
        # (torch import 등)가 표준 핸들을 조회하면 그 읽기가 끝날 때까지 막히는 교착을 피한다.
        proto_in = os.dup(0)
        null = os.open(os.devnull, os.O_RDONLY)
        os.dup2(null, 0)
        os.close(null)
        sys.stdin = open(os.devnull, "r", encoding="utf-8")
        self._in = os.fdopen(proto_in, "rb")

    def lines(self):
        for raw in self._in:
            line = raw.decode("utf-8", errors="replace").strip()
            if line:
                yield line

    def send(self, obj: dict):
        text = json.dumps(obj, ensure_ascii=False, separators=(",", ":"))
        with self._lock:
            self._out.write(text + "\n")
            self._out.flush()

    def result(self, req_id, result):
        self.send({"id": req_id, "result": result})

    def error(self, req_id, code: str, message_ko: str, detail: str = ""):
        self.send({"id": req_id, "error": {"code": code, "message_ko": message_ko, "detail": detail}})

    def event(self, req_id, event: str, **data):
        self.send({"event": event, "id": req_id, **data})
