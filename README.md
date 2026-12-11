# IVS 재학습 도구 (ivs-retrain-tool)

현장에서 검사기를 운용하는 작업자가 **새 불량·새 화각 이미지로 기존 검사기 모델을 다시 학습**시키기 위한 Windows 데스크톱 도구입니다.
비전 전문 지식 없이 "폴더 넣기 → 모델이 제안한 박스 확인·수정 → 저장" 흐름으로 학습 데이터를 만듭니다.

같은 코드에서 검사기별 앱 두 개를 빌드합니다.

| 앱 | 실행 파일 | 대상 검사기 | 특징 |
|---|---|---|---|
| 셀찍힘 재학습 도구 | `ivs-cell.exe` | 개소별 셀 찍힘(dent) | 클래스 2종(셀, 찍힘), 개소 8곳, 개소별 찍힘 모델 |
| 소팅머신 재학습 도구 | `ivs-sorting.exe` | 팔레트 셀 정렬·이물 | 클래스 6종(Base, Pallet, Blocked, OK, NG, Dirty), 4점 화각 보정 |

## 현재 상태

| 탭 | 상태 |
|---|---|
| 데이터셋 (배치 만들기, 4점 보정) | 구현 |
| 라벨링 (박스 편집, 모델 추론: 한 장 / 배치 전체) | 구현 |
| 학습 (셀찍힘: 모델·개소 고르기, 학습 시작·중지, 진행, 테스트 배치 평가, 학습 모델 등록) | 구현 (소팅머신은 다음 단계) |
| 결과 (점수 분포, GT + Pred, 내보내기) | 미구현 (다음 단계) |

- 포함된 모델은 가짜 데이터셋으로 만든 **초도 모델**입니다. 흐름 확인용이며 정확도 평가 대상이 아닙니다.
- 배포 빌드는 설치 파일 없이 `release\IVS_<도구>_<버전>\` 폴더(실행 exe + PyInstaller로 묶은 추론 워커)로 나옵니다. 기본 모델은 exe 안에 들어 있고, 모델과 워커는 첫 실행 때 `%LOCALAPPDATA%`로 옮겨 씁니다.

## 시작하기

설치·실행·테스트 방법은 **[docs/GETTING_STARTED.md](docs/GETTING_STARTED.md)** 를 보세요.

모델 가중치와 가짜 데이터셋은 git에 없습니다. 구글 드라이브에서 받아 레포 루트에 풉니다.

| 파일 | 풀면 생기는 위치 | 크기 |
|---|---|---|
| `ivs_models_20261209.zip` | `models/cell/…`, `models/sorting/…` | 약 200MB |
| `fake_ivs_dataset_20261209.zip` | `fake_ivs_dataset/fake_ivs_dataset/…` | 약 190MB |

드라이브 링크는 따로 공유합니다.

## 구조

```
UI (React + TypeScript, apps/desktop/src)
   │  Tauri IPC
Rust 백엔드 (apps/desktop/src-tauri) ── SQLite (배치·이미지 상태), 파일 관리
   │  stdin/stdout 줄 단위 JSON-RPC
Python 추론 워커 (worker/ivs_worker) ── ultralytics(YOLO) 추론, 4점 보정
```

```
apps/desktop/          Tauri 앱 (프런트 src/, 백엔드 src-tauri/)
profiles/              검사기별 프로파일: 클래스·개소·모델 키·프레임 규칙 (빌드 시 앱에 들어감)
worker/                Python 추론 워커와 테스트
pyproject.toml, uv.lock  Python 의존성 (uv, 워커·학습 공통 .venv / cu128 · cpu 그룹)
models/                모델 (git 제외, README만 있음)
scripts/               빌드·개발 실행 스크립트
scripts/train/         초도 모델 학습 스크립트 (원본 학습 코드를 그대로 호출)
THIRD_PARTY_LICENSES/  서드파티 라이선스 (labelImg, MIT)
```

## 알아둘 규칙

- **도구 선택은 빌드 시점에 정해집니다.** `IVS_TOOL=cell|sorting`으로 `profiles/<도구>.json`과 `src-tauri/tauri.<도구>.conf.json`이 골라집니다. 프로파일을 바꾸면 다시 빌드해야 합니다.
- **클래스 순서는 원본 검사기 코드 순서를 따릅니다.** 소팅머신은 데이터셋 빌더 순서(Base, Pallet, Blocked, OK, NG, Dirty)이며, 라벨 파일의 클래스 번호도 이 순서입니다.
- **가져오는 라벨 형식:** 배치 생성 창에서 YOLO(txt) · Pascal VOC(xml) · COCO(json) 중 고릅니다. VOC·COCO는 클래스 이름으로 맞추고, 배치 안에는 YOLO txt로 저장합니다.
- **데이터 위치:** `C:\IVS\<도구>` (배치, 이미지, 라벨, DB). 디버그 빌드에서만 `IVS_DATA_ROOT` 환경 변수로 바꿀 수 있습니다.
- **모델 등록:** `models/<도구>/<모델 id>/meta.json`에 형식·가중치 파일·class_map·개소(site)를 적습니다. 예시는 드라이브의 모델 묶음에 있습니다.

## 라이선스

라벨 편집 화면은 labelImg(MIT)를 참고했습니다. `THIRD_PARTY_LICENSES/`를 보세요.
