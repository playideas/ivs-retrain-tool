# Getting Started

Windows 10/11 기준입니다. 명령은 PowerShell에서 레포 루트(`ivs-retrain-tool/`)를 기준으로 적었습니다.

## 1. 준비물

| 항목 | 버전 (개발 환경 기준) | 비고 |
|---|---|---|
| Node.js | 20 이상 | 프런트 빌드 |
| Rust | stable (rustup, MSVC 툴체인) | Visual Studio Build Tools의 "C++ 데스크톱 개발" 필요 |
| WebView2 런타임 | 최신 | Windows 11은 기본 설치 |
| Python | 3.10 | 추론 워커 (`.venv`) |
| Python | 3.11 | 초도 모델 학습 스크립트를 돌릴 때만 (`.venv-train`) |
| NVIDIA GPU + CUDA 12.6 드라이버 | 선택 | 없어도 CPU로 추론은 됩니다(느림) |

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
# 추론 워커 (앱이 디버그 실행 시 레포의 .venv\Scripts\python.exe -m ivs_worker 로 띄웁니다)
py -3.10 -m venv .venv
.venv\Scripts\python.exe -m pip install -r worker\requirements.txt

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
- 디버그 실행 파일은 레포의 `models/<도구>/`와 `target\debug\models`에서 모델을 읽습니다. 모델을 바꿨는데 목록이 그대로면 `target\debug\models`에 남은 옛 복사본을 지우세요.

## 5. 처음 써 보기 (가짜 데이터셋)

데이터셋 폴더: `fake_ivs_dataset\fake_ivs_dataset\`

### 셀찍힘 도구

1. **데이터셋 탭 → [배치 생성]** → `cell\CL_unlabeled` 폴더를 끌어다 놓기 → 개소 `Cathode Cup Lower` → [생성]
2. 배치를 열고 이미지를 더블클릭하면 **라벨링 탭**이 열립니다.
3. 모델 선택에서 **셀 검출 (KFD)** → [모델 추론]: 셀 박스가 점선(미저장)으로 생깁니다.
4. **Cathode Cup Lower Fault**로 바꿔 [모델 추론]: 셀 안의 찍힘 박스가 추가됩니다. 찍힘 모델은 셀 박스가 있어야 돌아갑니다.
5. **[전체 추론]**: 저장 안 된 이미지 전체에 같은 순서(셀 검출 → 찍힘)로 돌리면 "추론됨" 표시가 붙습니다. 이미지를 열어 확인하고 넘기면 저장됩니다.

라벨이 있는 배치를 보려면 `cell\AU_trainval_01`을 개소 `Anode Cup Upper`로 넣으세요. 모델 목록에는 배치 개소에 맞는 모델만 나옵니다(현재 초도 모델은 Anode Cup Upper, Cathode Cup Lower 두 개소만 있음).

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

## 7. 설치 파일 빌드

```powershell
scripts\build_cell.ps1      # → release\IVS_Cell_Setup_<버전>.exe
scripts\build_sorting.ps1   # → release\IVS_Sorting_Setup_<버전>.exe
```

`models/<도구>/`가 설치 파일에 들어가므로 먼저 모델을 풀어 두어야 합니다. 추론 워커(PyInstaller)는 아직 설치 파일에 묶이지 않습니다.

## 8. 초도 모델 학습 스크립트 (선택)

`scripts/train/`은 원본 학습 코드를 그대로 호출해 초도 모델을 만들고 `models/<도구>/<id>/`에 등록합니다.

```powershell
py -3.11 -m venv .venv-train
.venv-train\Scripts\python.exe -m pip install -r scripts\train\requirements.txt
```

| 스크립트 | 하는 일 | 필요한 외부 코드 (레포에 없음) |
|---|---|---|
| `build_datasets.py` | 라벨 → 학습 데이터셋 | IVS.DATASET.BUILDER 실행 파일 (`--builder`) |
| `yolo_initial.py` | KFD · 셀 OD · 개소 Fault (YOLOv8) | 없음 (ultralytics) |
| `deepsad_initial.py` | 소팅 셀 AD | DeepSAD 레포 (`--deepsad`) |
| `efficientad_initial.py` | 소팅 팔레트 AD | EfficientAD 레포 (`--efficientad`) |

각 스크립트 첫 줄 주석에 실행 예시가 있습니다.

## 문제 해결

- **`scripts\*.ps1` 실행 시 "디지털 서명되지 않았습니다" / 실행 정책 오류:** zip으로 받은 경우 위 2단계의 `Unblock-File`을 실행하세요. 회사 PC 정책으로 그래도 막히면 `powershell -ExecutionPolicy Bypass -File scripts\dev_cell.ps1`처럼 그 실행에만 정책을 풀어 실행할 수 있습니다.
- **pip 설치 중 `UnicodeDecodeError: 'cp949'`:** requirements 파일에 한글이 들어가면 한글 Windows의 pip가 읽지 못합니다. requirements 파일은 영문으로만 유지하세요.
- **모델을 처음 고르면 [모델 추론] 버튼이 몇 초간 꺼져 있음:** 추론 엔진(워커)을 띄우고 모델을 불러오는 중입니다. 잠시 기다리면 켜집니다.
- **모델 목록이 비어 있음:** `models/<도구>/`가 풀려 있는지, 배치 개소에 맞는 모델이 있는지 확인하세요.
- **EfficientAD 학습 시 교사 가중치 다운로드가 SSL 오류로 실패:** 사내망 인증서 문제입니다. 파일을 직접 받아(sha256 확인) anomalib 캐시 폴더에 두면 됩니다.
- **프로파일(클래스·개소)을 바꿨는데 화면이 그대로:** 프로파일은 빌드 시 들어가므로 다시 빌드하세요.
