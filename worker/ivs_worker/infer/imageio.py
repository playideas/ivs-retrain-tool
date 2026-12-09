"""이미지 읽기: 한글 경로에서도 동작하도록 바이트로 읽어 디코딩한다."""
import numpy as np

from ..protocol import RpcError


def read_bgr(path: str) -> np.ndarray:
    import cv2

    try:
        data = np.fromfile(path, dtype=np.uint8)
    except OSError as e:
        raise RpcError("FILE_NOT_FOUND", "이미지 파일을 읽을 수 없습니다.", f"{path}: {e}")
    img = cv2.imdecode(data, cv2.IMREAD_COLOR)
    if img is None:
        raise RpcError("DECODE_FAILED", "이미지를 해석할 수 없습니다.", path)
    return img
