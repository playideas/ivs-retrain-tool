"""학습 데이터 만들기: Pilab IVS.DATASET.BUILDER(cd_dataset_build.exe)를 그대로 실행한다 (설계 11.2.1)

여기서 하는 일은 빌더 입력 폴더를 만드는 것뿐이다.
- 입력: job의 배치 중 "저장됨" 이미지 (Rust가 파일 목록을 넘긴다)
- 묶음(bundle) 구성은 원본 빌더의 단위를 따른다 (cell_damage/docs/dataset_build_design.md)
  - 셀 OD: 배치 하나가 묶음 하나 `src\\<배치>\\images|labels\\`. 빌더가 묶음마다 층화 분할한 뒤 하나로 병합한다
  - Fault OD: 빌더는 묶음마다 Fault 데이터셋을 따로 만든다(묶음 = 모델 하나의 데이터). 고른 개소의 배치를
    모두 묶음 하나 `src\\data\\`에 넣고 배치마다 하위 폴더 하나: images\\<배치>\\, labels\\<배치>\\
- 클래스 번호는 이름 기준으로 빌더 번호로 바꾼다: 셀찍힘 빌더 0 Cell, 1 Fault, 2 LargeFault (cell_damage/README.md)
- 분할: 학습·검증 배치 전체를 빌더가 valid 비율로 나눈다(설계서 14쪽 "8:2 자동 분할"). 테스트 비율은 0 —
  테스트 배치는 따로 평가한다.
"""
import logging
import os
import shutil
import subprocess
import time
from pathlib import Path

from .report import Reporter, TrainError

log = logging.getLogger("ivs_worker.train.builder")

CELL_BUILDER = {"cell": 0, "dent": 1}  # 프로파일 key → 빌더 번호
BUNDLE = "data"  # Fault OD 묶음 이름
CREATE_NO_WINDOW = 0x08000000

RULE_TEXT = {
    "C0_malformed_line": "라벨 줄 형식이 잘못됨",
    "C1_multiple_cells": "셀 박스가 2개 이상",
    "C2_duplicate_stem": "확장자만 다른 같은 이름의 이미지",
}


def remap_label(text: str, classes: list[str], to_id: dict[str, int]) -> str:
    """배치 라벨(프로파일 순서) → 빌더 번호. 프로파일에 없는 번호와 빌더에 없는 클래스는 버린다."""
    out = []
    for ln in text.splitlines():
        v = ln.split()
        if len(v) != 5:
            if v:
                out.append(ln.strip())  # 빌더가 C0로 잡도록 그대로 둔다
            continue
        try:
            idx = int(v[0])
        except ValueError:
            out.append(ln.strip())
            continue
        if not 0 <= idx < len(classes):
            continue
        new = to_id.get(classes[idx])
        if new is None:
            continue
        out.append(" ".join([str(new), *v[1:]]))
    return "\n".join(out) + ("\n" if out else "")


def _link_or_copy(src: Path, dst: Path):
    try:
        os.link(src, dst)  # 같은 드라이브면 하드링크(복사 없음). 빌더는 읽기만 한다.
    except OSError:
        shutil.copy2(src, dst)


def stage(batches: list[dict], classes: list[str], src_root: Path, rep: Reporter, per_batch: bool) -> dict[str, tuple[str, str]]:
    """빌더 입력 폴더를 만든다. per_batch면 배치마다 묶음 하나(셀 OD), 아니면 묶음 하나에 배치별 하위 폴더(Fault OD).
    돌려주는 값: 빌더가 출력하는 경로(<묶음>/<묶음 안 경로>) → (배치 이름, 파일 이름)"""
    if src_root.exists():
        shutil.rmtree(src_root)
    index = {}
    for b in batches:
        if per_batch:
            img_dst, lbl_dst = src_root / b["name"] / "images", src_root / b["name"] / "labels"
            key = f"{b['name']}/"
        else:
            img_dst = src_root / BUNDLE / "images" / b["name"]
            lbl_dst = src_root / BUNDLE / "labels" / b["name"]
            key = f"{BUNDLE}/{b['name']}/"
        img_dst.mkdir(parents=True, exist_ok=True)
        lbl_dst.mkdir(parents=True, exist_ok=True)
        images_dir, labels_dir = Path(b["images_dir"]), Path(b["labels_dir"])
        for im in b["images"]:
            rep.check_stop()
            f = im["file"]
            _link_or_copy(images_dir / f, img_dst / f)
            stem = Path(f).stem
            lbl = labels_dir / f"{stem}.txt"
            text = lbl.read_text(encoding="utf-8-sig") if lbl.is_file() else ""
            (lbl_dst / f"{stem}.txt").write_text(remap_label(text, classes, CELL_BUILDER), encoding="utf-8")
            index[key + f] = (b["name"], f)
    return index


def violations(output: str, index: dict[str, tuple[str, str]]) -> list[dict]:
    """빌더 오류 출력 `  <묶음>/<경로>: C1_multiple_cells` → [{batch, file, rule, text}]"""
    out = []
    for ln in output.splitlines():
        ln = ln.strip()
        if ": C" not in ln:
            continue
        path, _, code = ln.rpartition(": ")
        path = path.replace("\\", "/")
        batch, file = index.get(path, ("", path))
        out.append({"batch": batch, "file": file, "rule": code, "text": RULE_TEXT.get(code, code)})
    return out


def run(exe: Path, args: list[str], rep: Reporter, log_file: Path) -> tuple[int, str]:
    """빌더 실행. 출력은 log_file에 남기고 돌려준다. 중지 요청이 오면 빌더를 끝낸다."""
    if not exe.is_file():
        raise TrainError("BUILDER_MISSING", "학습 데이터 변환 도구가 없습니다.", str(exe))
    log.info("$ %s %s", exe.name, " ".join(args))
    with open(log_file, "w", encoding="utf-8", errors="replace") as lf:
        p = subprocess.Popen(
            [str(exe), *args],
            stdout=lf,
            stderr=subprocess.STDOUT,
            stdin=subprocess.DEVNULL,
            cwd=str(exe.parent),
            creationflags=CREATE_NO_WINDOW if os.name == "nt" else 0,
        )
        while p.poll() is None:
            if rep.stop_requested():
                p.kill()
                p.wait()
                rep.check_stop()
            time.sleep(0.3)
    text = log_file.read_text(encoding="utf-8", errors="replace")
    for ln in text.splitlines()[-40:]:
        log.info("builder| %s", ln)
    return p.returncode, text


def build(job: dict, rep: Reporter, work: Path) -> Path:
    """빌더를 돌려 data.yaml 경로를 돌려준다"""
    pipeline = job["train"]["pipeline"]
    tr = job.get("training") or {}
    valid = float((tr.get("split") or {}).get("valid", 0.2))
    seed = int((tr.get("split") or {}).get("seed", 0))
    index = stage(job["trainval_batches"], job["classes"], work / "src", rep, per_batch=pipeline == "cell_od")
    if not index:
        raise TrainError("NO_DATA", "학습·검증에 쓸 저장된 이미지가 없습니다.")
    dst = work / "datasets"
    # 두 데이터셋 비율을 같게 넘긴다(다르면 빌더가 프레임이 서로 다른 분할에 들어갈 수 있다고 경고)
    args = [
        "--src", str(work / "src"), "--dst", str(dst), "--overwrite", "--seed", str(seed),
        "--model", "cell_od" if pipeline == "cell_od" else "fault_od",
        "--cell-val-ratio", str(valid), "--cell-test-ratio", "0",
        "--fault-val-ratio", str(valid), "--fault-test-ratio", "0",
    ]
    if pipeline == "cell_fault":
        blur = tr.get("faultBlur") or {}
        margin = blur.get("margin") or [0, 0]
        args += [
            "--fault-blur", "--fault-blur-ksize", str(int(blur.get("ksize", 31))),
            "--fault-blur-margin", f"{margin[0]},{margin[1]}",
        ]
    code, out = run(Path(job["builder_dir"]) / "cd_dataset_build.exe", args, rep, work / "builder.log")
    if code == 3:
        v = violations(out, index)
        first = ", ".join(f"{x['batch']}/{x['file']} ({x['text']})" for x in v[:5])
        more = f" 외 {len(v) - 5}장" if len(v) > 5 else ""
        raise TrainError("LABEL_RULE", f"라벨 규칙에 어긋난 이미지 {len(v)}장이 있어 학습하지 않았습니다: {first}{more}", out[-4000:])
    if code != 0:
        raise TrainError("BUILDER_FAILED", "학습 데이터를 만들지 못했습니다.", f"exit {code}\n{out[-4000:]}")
    yaml = dst / "cell_od" / "data.yaml" if pipeline == "cell_od" else dst / "fault_od" / BUNDLE / "data.yaml"
    if not yaml.is_file():
        # Fault 이미지가 하나도 없으면 빌더가 fault_od 묶음을 만들지 않는다
        raise TrainError("NO_DATA", "학습에 쓸 찍힘 라벨이 없습니다." if pipeline == "cell_fault" else "학습 데이터를 만들지 못했습니다.", str(yaml))
    return yaml
