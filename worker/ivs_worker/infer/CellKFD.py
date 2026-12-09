"""셀찍힘 셀 검출(KFD) 어댑터 (설계 11.2 표)

현재는 ultralytics 기본 어댑터와 같다. 현행 모델의 전처리(입력 크기 등)가 정해지면
학습 담당자가 이 파일을 프로젝트에 맞게 바꾼다.
"""
from .ultralytics_adapter import UltralyticsAdapter


class Adapter(UltralyticsAdapter):
    pass
