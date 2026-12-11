# Getting Started

Windows 10/11 기준입니다. 명령은 PowerShell에서 레포 루트(`ivs-retrain-tool/`)를 기준으로 적었습니다.

## 1. 준비물

| 항목 | 버전 (개발 환경 기준) | 비고 |
|---|---|---|
| Node.js | 20 이상 | 프런트 빌드 |
| Rust | stable (rustup, MSVC 툴체인) | Visual Studio Build Tools의 "C++ 데스크톱 개발" 필요 |
| WebView2 런타임 | 최신 | Windows 11은 기본 설치 |
| [uv](https://docs.astral.sh/uv/) | 최신 | Python 3.12와 의존성을 `pyproject.toml` · `uv.lock` 기준으로 설치합니다. Python을 따로 설치하지 않아도 uv가 받습니다 |
| NVIDIA GPU + CUDA 12.8을 지원하는 드라이버 | 선택 | PyTorch는 CUDA 12.8 빌드(cu128)입니다. RTX 50 시리즈는 cu128부터 지원됩니다. GPU가 없어도 CPU로 추론은 됩니다(느림) |

`cargo`가 PATH에 없으면 `$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"`를 먼저 실행하세요. 빌드 스크립트는 이 경로를 자동으로 추가합니다.

## 2. 받기

```powershell
git clone https://github.com/playideas/ivs-retrain-tool.git
cd ivs-retrain-tool
```

GitHub에서 **zip으로 내려받았다면** 파일에 "인터넷에서 받음" 표시가 붙어 PowerShell이 `scripts\*.ps1` 실행을 막습니다(`디지털 서명되지 않았습니다` 오류). git clone으로 받았다면 필요 없습니다.

```powershell
# 압축을 풀기 전에 zip 파일 자체의 표시를 풀면, 풀린 파일에는 표시가 붙지 않습니다
Unblock-File "$env:USERPROFILE\Downloads\ivs-retrain-tool-main.zip"

# 이미 풀었다면 레포 폴더에서
Get-ChildItem -Recurse -File | Unblock-File
```

따로 공유받은 구글 드라이브에서 두 파일을 받아 **레포 루트에서** 풉니다.

```powershell
Expand-Archive ivs_models_20261209.zip -DestinationPath .
Expand-Archive fake_ivs_dataset_20261209.zip -DestinationPath .
```

풀고 나면 다음 폴더가 있어야 합니다.

```
models/cell/cell_cellkfd_…/meta.json
models/sorting/sorting_kfd_…/meta.json
fake_ivs_dataset/fake_ivs_dataset/cell/…
fake_ivs_dataset/fake_ivs_dataset/sorting/…
```

## 3. 환경 만들기

```powershell
# Python 환경: 추론 워커와 학습 스크립트가 함께 쓰는 레포의 .venv
# (앱은 디버그 실행 시 .venv\Scripts\python.exe -m ivs_worker 로 워커를 띄웁니다)
uv sync                                   # NVIDIA GPU (CUDA 12.8 빌드, 기본)
# uv sync --no-default-groups --group cpu # GPU 없는 개발 PC (CPU 빌드)

# 프런트 의존성
cd apps\desktop
npm ci
cd ..\..
```

## 4. 실행

```powershell
scripts\dev_cell.ps1      # 셀찍힘 도구 (핫 리로드)
scripts\dev_sorting.ps1   # 소팅머신 도구
```

개발 서버 없이 디버그 실행 파일만 만들려면:

```powershell
cd apps\desktop
$env:IVS_TOOL = "sorting"   # 또는 cell
npx tauri build --debug --no-bundle --config src-tauri/tauri.sorting.conf.json
# → src-tauri\target\debug\ivs-sorting.exe
```

- 데이터는 `C:\IVS\<도구>`에 쌓입니다. 시험용으로 따로 두려면 디버그 빌드에서 `$env:IVS_DATA_ROOT = "D:\ivs_test\cell"`처럼 지정하고 실행하세요.
- 디버그 실행 파일은 레포의 `models/<도구>/`에서 모델을 바로 읽습니다.

## 5. 처음 써 보기 (가짜 데이터셋)

데이터셋 폴더: `fake_ivs_dataset\fake_ivs_dataset\`

### 셀찍힘 도구

1. **데이터셋 탭 → [배치 생성]** → `cell\CL_unlabeled` 폴더를 끌어다 놓기 → 개소 `Cathode Cup Lower` → [생성]
2. 배치를 열고 이미지를 더블클릭하면 **라벨링 탭**이 열립니다.
3. 모델 선택에서 **셀 검출 (KFD)** → [모델 추론]: 셀 박스가 점선(미저장)으로 생깁니다.
4. **Cathode Cup Lower Fault**로 바꿔 [모델 추론]: 셀 안의 찍힘 박스가 추가됩니다. 찍힘 모델은 셀 박스가 있어야 돌아갑니다.
5. **[전체 추론]**: 저장 안 된 이미지 전체에 같은 순서(셀 검출 → 찍힘)로 돌리면 "추론됨" 표시가 붙습니다. 이미지를 열어 확인하고 넘기면 저장됩니다.

라벨이 있는 배치를 보려면 `cell\AU_trainval_01`을 개소 `Anode Cup Upper`로 넣으세요. 모델 목록에는 배치 개소와 상관없이 셀찍힘 모델이 모두 나옵니다(개소별 Fault 초도 모델은 현재 Anode Cup Upper, Cathode Cup Lower 두 개).

### 소팅머신 도구

1. **[배치 생성]** → `sorting\M1_raw_camA_tilt` → 4점 칸의 **[지정]** → 팔레트 네 모서리 클릭 → [적용] → [생성]. 이미 정면인 폴더(`M1_unlabeled`, `M1_test` 등)는 [그대로 사용].
2. `sorting\M1_unlabeled` 배치에서 **KFD (키프레임 판정)** → **셀 OD (셀 검출)** 순서로 추론합니다. 셀 OD는 Pallet 박스가 정확히 1개 있어야 돌아가고, Blocked 프레임은 건너뜁니다.
3. 팔레트 AD · 셀 AD는 판정 전용 모델이라 박스 추론 버튼이 꺼집니다.

| 폴더 | 내용 |
|---|---|
| `cell\AU_*`, `cell\CL_*` | 개소별 trainval(라벨 있음) / test / unlabeled(라벨 없음) |
| `sorting\M1_trainval_*`, `M1_test` | 라벨 있음 (정면 화각) |
| `sorting\M1_unlabeled` | 라벨 없음, 초도 라벨링 시험용 |
| `sorting\M1_raw_cam*` | 화각이 틀어진 원본 (4점 보정 시험용) |
| `_meta\` | manifest, split, 기대값 csv |

## 6. 테스트

```powershell
# Rust (기본 IVS_TOOL=cell)
cd apps\desktop\src-tauri
cargo test
cd ..

# 프런트
npm test
npx tsc --noEmit
cd ..\..

# 워커
cd worker
..\.venv\Scripts\python.exe -m unittest discover tests
cd ..
```

`cargo test`의 `#[ignore]` 테스트는 가짜 데이터셋과 실제 워커가 필요한 수동 시험입니다. 실행 방법은 `apps/desktop/src-tauri/src/dataset/fake_dataset_check.rs`의 각 테스트 주석에 있습니다.

## 7. 배포용 실행 파일 빌드

설치 파일 없이 **바로 실행하는 exe**와 추론 워커 폴더로 나옵니다. 폴더째 전달하면 됩니다(폐쇄망 PC에서 추가로 받을 것 없음).

```powershell
scripts\build_worker.ps1    # 추론 워커만 다시 묶기 → worker\dist\ivs_worker\ (두 도구 공통)
scripts\build_cell.ps1      # → release\IVS_Cell_<버전>\
scripts\build_sorting.ps1   # → release\IVS_Sorting_<버전>\
```

```
release\IVS_Sorting_<버전>\
  IVS_Sorting_<버전>.exe   ← 이것을 실행
  worker\                  추론 워커 (PyInstaller onedir, CUDA 12.8 PyTorch 포함, 약 수 GB)
```

- 워커 폴더에는 학습 탭이 쓰는 것도 함께 들어갑니다(레포에 없으니 빌드 전에 준비).
  - `.tools\ivs_dataset_builder\` : IVS.DATASET.BUILDER 실행 파일(`cd_dataset_build.exe`, `sm_dataset_build.exe`)과 `opencv_world4100.dll` → 워커의 `builder\`
  - `.tools\weights\yolov8s.pt`, `yolov8m.pt` : YOLO 학습 기본 가중치 → 워커의 `weights\`. 없으면 Ultralytics 공식 릴리스에서 받습니다.
    ```powershell
    New-Item -ItemType Directory -Force .tools\weights | Out-Null
    foreach ($m in "yolov8s", "yolov8m") { curl.exe -L -o ".tools\weights\$m.pt" "https://github.com/ultralytics/assets/releases/download/v8.3.0/$m.pt" }
    ```
- 도구 빌드는 `worker\dist\ivs_worker\`가 없으면 워커부터 묶습니다. 워커 코드나 의존성을 바꿨으면 `build_worker.ps1`을 먼저 실행하세요. 워커 빌드는 `uv sync --group build`로 cu128 torch와 PyInstaller를 맞춘 뒤 묶습니다.
- `models/<도구>/`의 기본 모델이 exe 안에 들어가므로 먼저 모델을 풀어 두어야 합니다(없으면 빌드가 멈춥니다).
- 처음 실행할 때 모델과 워커를 `%LOCALAPPDATA%\com.playidealab.ivs.<도구>\resources\`(`models\`, `worker\`)로 옮겨 놓고 씁니다. 워커 복사에 1~2분 걸릴 수 있으며, 그동안 라벨링 탭에 "추론 엔진을 준비하는 중"이 표시됩니다. 다음 실행부터는 바로 씁니다. exe나 워커가 새 빌드로 바뀌면 다시 옮깁니다.
- 작업 데이터는 지금처럼 `C:\IVS\<도구>`에 쌓입니다.
- **바탕화면 바로가기:** 배포 폴더(exe 옆에 `worker\`가 있음)에서 처음 실행하면 "바탕화면에 바로가기를 만들까요?"라고 묻습니다. 바로가기 이름은 버전 없이 도구별로 고정(`셀찍힘 재학습 도구`, `소팅머신 재학습 도구`)이고, 대상·작업 폴더·아이콘은 실행한 exe를 따릅니다. 답은 exe 경로별로 `%LOCALAPPDATA%\com.playidealab.ivs.<도구>\shortcut.json`에 남아 같은 exe에서는 다시 묻지 않습니다. 개발 실행(`tauri dev`)과 worker 없이 exe만 실행할 때는 묻지 않습니다.
- **새 버전 배포:** 새 버전 폴더(`IVS_<도구>_<새 버전>\`)를 통째로 복사해 그 안의 exe를 한 번 실행합니다. 바탕화면 바로가기가 옛 버전 exe를 가리키면 "바탕화면 바로가기를 새 버전으로 바꿀까요?"라고 묻고, [바꾸기]를 누르면 같은 이름의 바로가기를 새 exe로 덮어씁니다. 옛 버전 폴더는 확인이 끝난 뒤 지워도 됩니다(작업 데이터는 `C:\IVS`에 있음).
- 화면 엔진으로 PC에 설치된 **Microsoft Edge WebView2 런타임**을 씁니다(Windows 11 기본 포함, Windows 10은 대부분 Windows 업데이트로 설치됨). 없으면 안내 창을 띄우고 종료합니다.

## 8. 학습 탭 (셀찍힘)

학습 탭에서 모델 하나와 개소를 고르고 [학습 시작]을 누르면, 고른 개소의 배치 중 용도를 켠 배치의 "저장됨" 이미지로 학습합니다(설계서 14·15쪽).

- 학습은 워커 실행 파일을 학습 모드(`ivs_worker --train`)로 따로 띄워서 합니다. 순서: IVS.DATASET.BUILDER(`cd_dataset_build`)로 학습 데이터 만들기(학습·검증 배치를 8:2로 분할, Fault는 셀 바깥 블러) → YOLO 학습(셀 검출 YOLOv8m, 개소별 Fault YOLOv8s) → 테스트 배치 추론 → 결과 저장
- 결과는 `C:\IVS\cell\runs\current\`에 최근 1회만 남습니다(`result.json`, `progress.jsonl`, `train.log`, `job.json`). 학습한 모델은 `C:\IVS\cell\.internal\models\<모델 id>\`에 등록되어 라벨링 탭 모델 목록에 "학습"으로 바로 나옵니다.
- 학습 설정(에포크, 입력 크기, 분할 비율, sweep 조합 batch × weight_decay, Fault 블러)은 화면에 보이지 않고 `profiles/cell.json`의 `models[].train`과 `training`에 있습니다. **지금 값은 임시값이며 담당자 확인이 필요합니다**(셀 검출 30 에포크, Fault 60 에포크, batch 16, weight_decay 0.0005 한 조합).
- 라벨 규칙 위반 이미지(셀 박스 2개 이상 등)가 있으면 빌더가 멈추고 학습은 "실패"로 끝납니다. 어느 이미지인지는 `runs\current\train.log`와 앱 로그에 남습니다.
- 개발 실행(`tauri dev`)에서는 레포 `.venv`로 학습하고, 빌더·가중치는 레포 `.tools\`에서 읽습니다.

## 9. 초도 모델 학습 스크립트 (선택)

`scripts/train/`은 원본 학습 코드를 그대로 호출해 초도 모델을 만들고 `models/<도구>/<id>/`에 등록합니다. 3장의 `.venv`에 학습 의존성(anomalib 2.7.0 고정, lightning 등)도 들어 있으므로 따로 환경을 만들 필요가 없습니다.

| 스크립트 | 하는 일 | 필요한 외부 코드 (레포에 없음) |
|---|---|---|
| `build_datasets.py` | 라벨 → 학습 데이터셋 | IVS.DATASET.BUILDER 실행 파일 (`--builder`) |
| `yolo_initial.py` | KFD · 셀 OD · 개소 Fault (YOLOv8) | 없음 (ultralytics) |
| `deepsad_initial.py` | 소팅 셀 AD | DeepSAD 레포 (`--deepsad`) |
| `efficientad_initial.py` | 소팅 팔레트 AD | EfficientAD 레포 (`--efficientad`) |

각 스크립트 첫 줄 주석에 실행 예시가 있습니다.

## 문제 해결

- **`scripts\*.ps1` 실행 시 "디지털 서명되지 않았습니다" / 실행 정책 오류:** zip으로 받은 경우 위 2단계의 `Unblock-File`을 실행하세요. 회사 PC 정책으로 그래도 막히면 `powershell -ExecutionPolicy Bypass -File scripts\dev_cell.ps1`처럼 그 실행에만 정책을 풀어 실행할 수 있습니다.
- **의존성을 바꾸려면:** `pyproject.toml`을 고친 뒤 `uv lock`으로 `uv.lock`을 갱신하고 `uv sync`를 실행하세요. torch는 CUDA 빌드마다 다른 인덱스에서 받으므로 `[dependency-groups]`의 `cu128` · `cpu` 그룹에 둡니다.
- **GPU가 있는데 `torch.cuda.is_available()`이 False:** CPU 그룹으로 설치했거나 드라이버가 CUDA 12.8을 지원하지 않는 것입니다. 드라이버를 확인하고 `uv sync`(cu128)로 다시 맞추세요.
- **모델을 처음 고르면 [모델 추론] 버튼이 몇 초간 꺼져 있음:** 추론 엔진(워커)을 띄우고 모델을 불러오는 중입니다. 잠시 기다리면 켜집니다.
- **모델 목록이 비어 있음:** `models/<도구>/`가 풀려 있는지 확인하세요.
- **EfficientAD 학습 시 교사 가중치 다운로드가 SSL 오류로 실패:** 사내망 인증서 문제입니다. 파일을 직접 받아(sha256 확인) anomalib 캐시 폴더에 두면 됩니다.
- **프로파일(클래스·개소)을 바꿨는데 화면이 그대로:** 프로파일은 빌드 시 들어가므로 다시 빌드하세요.
