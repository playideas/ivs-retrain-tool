"""학습 데이터셋 만들기: Pilab IVS.DATASET.BUILDER 실행 파일을 그대로 실행한다 (2026-12-09 사용자 결정)

여기서 하는 일은 빌더 입력 폴더를 만드는 것뿐이다.
- 클래스 번호를 **이름 기준으로** 빌더(현장 라벨링 툴) 번호로 바꾼다. 원본 폴더의 classes.txt(없으면 프로파일 순서)를 따른다.
    소팅머신 빌더: 0 Base, 1 Pallet, 2 Blocked, 3 OK, 4 NG, 5 Dirty   (sortingmachine/include/sortingmachine/class_ids.h)
    셀찍힘 빌더:   0 Cell, 1 Fault, 2 LargeFault                       (cell_damage/README.md) ← 프로파일 cell→Cell, dent→Fault
- 소팅머신 빌더는 1280×720·1920×1080 프레임만 받는다. 가짜 데이터셋(960×720)은 --resize 1280x720으로 늘려서 넣는다(가짜 데이터 전용).
- 셀찍힘은 개소별 Fault 모델을 만들기 위해 개소마다 묶음 폴더 하나로 넣는다(빌더는 묶음마다 fault_od 데이터셋을 만든다).

입력은 지금은 가짜 데이터셋의 split csv(train+valid)다. Phase 2에서는 앱 배치 목록으로 바뀐다(11.3).

예 (레포 루트):
  .venv-train\\Scripts\\python.exe scripts\\train\\build_datasets.py sorting --data fake_ivs_dataset\\fake_ivs_dataset ^
      --builder .tools\\ivs_dataset_builder --work <작업 폴더> --resize 1280x720
  .venv-train\\Scripts\\python.exe scripts\\train\\build_datasets.py cell --data fake_ivs_dataset\\fake_ivs_dataset ^
      --builder .tools\\ivs_dataset_builder --work <작업 폴더> --site-map AU="Anode Cup Upper" CL="Cathode Cup Lower"
"""
import argparse
import csv
import json
import shutil
import subprocess
import sys
from pathlib import Path

import cv2
import numpy as np

REPO = Path(__file__).resolve().parents[2]

SORTING_BUILDER = ["Base", "Pallet", "Blocked", "OK", "NG", "Dirty"]
CELL_BUILDER = {"cell": 0, "dent": 1}  # 프로파일 key → 빌더 번호 (2 LargeFault는 프로파일에 없음)


def profile_classes(tool):
    p = json.loads((REPO / "profiles" / f"{tool}.json").read_text(encoding="utf-8"))
    return [c["key"] for c in p["classes"]]


def folder_classes(folder: Path, tool: str) -> list[str]:
    f = folder / "classes.txt"
    if f.is_file():
        return [ln.strip() for ln in f.read_text(encoding="utf-8-sig").splitlines() if ln.strip()]
    return profile_classes(tool)


def remap_label(src: Path, names: list[str], to_id) -> str:
    out = []
    if src.is_file():
        for ln in src.read_text(encoding="utf-8").splitlines():
            v = ln.split()
            if len(v) != 5:
                continue
            new = to_id(names[int(v[0])])
            if new is None:
                continue
            out.append(" ".join([str(new), *v[1:]]))
    return "\n".join(out) + ("\n" if out else "")


def split_rows(data: Path, tool: str):
    with open(data / "_meta" / "split_train_valid_test.csv", encoding="utf-8-sig") as f:
        return [r for r in csv.DictReader(f) if r["tool"] == tool and r["split"] in ("train", "valid")]


def copy_image(src: Path, dst: Path, resize):
    dst.parent.mkdir(parents=True, exist_ok=True)
    if not resize:
        shutil.copy2(src, dst)
        return
    img = cv2.imdecode(np.fromfile(str(src), np.uint8), cv2.IMREAD_COLOR)
    if (img.shape[1], img.shape[0]) != resize:
        img = cv2.resize(img, resize, interpolation=cv2.INTER_LINEAR)
    ok, buf = cv2.imencode(src.suffix, img, [cv2.IMWRITE_JPEG_QUALITY, 95])
    buf.tofile(str(dst))


def run(exe: Path, args: list[str]):
    print("$", exe.name, " ".join(args), flush=True)
    r = subprocess.run([str(exe), *args])
    if r.returncode != 0:
        sys.exit(f"{exe.name} 실패 (종료 코드 {r.returncode})")


def build_sorting(a):
    stage = a.work / "sm_src"
    if stage.exists():
        shutil.rmtree(stage)
    resize = tuple(int(x) for x in a.resize.lower().split("x")) if a.resize else None
    cache = {}
    to_id = lambda n: SORTING_BUILDER.index(n) if n in SORTING_BUILDER else None  # noqa: E731
    n = 0
    for r in split_rows(a.data, "sorting"):
        folder = a.data / r["folder"]
        names = cache.setdefault(folder, folder_classes(folder, "sorting"))
        src = folder / r["file"]
        sub = Path(r["folder"]).name
        copy_image(src, stage / "images" / sub / src.name, resize)
        (stage / "labels" / sub).mkdir(parents=True, exist_ok=True)
        (stage / "labels" / sub / f"{src.stem}.txt").write_text(remap_label(src.with_suffix(".txt"), names, to_id), encoding="utf-8")
        n += 1
    print(f"소팅 프레임 {n}장 → {stage}")
    out = a.work / "sm_datasets"
    run(a.builder / "sm_dataset_build.exe", ["--src", str(stage), "--dst", str(out), "--overwrite", *a.extra])


def build_cell(a):
    stage = a.work / "cd_src"
    if stage.exists():
        shutil.rmtree(stage)
    site_map = dict(kv.split("=", 1) for kv in a.site_map)
    cache = {}
    to_id = lambda n: CELL_BUILDER.get(n)  # noqa: E731
    counts = {}
    for r in split_rows(a.data, "cell"):
        folder = a.data / r["folder"]
        code = Path(r["folder"]).name.split("_")[0]
        if code not in site_map:
            continue
        bundle = code  # 개소 코드 = 묶음 이름 (fault_od/<묶음>/)
        names = cache.setdefault(folder, folder_classes(folder, "cell"))
        src = folder / r["file"]
        sub = Path(r["folder"]).name
        copy_image(src, stage / bundle / "images" / sub / src.name, None)
        (stage / bundle / "labels" / sub).mkdir(parents=True, exist_ok=True)
        (stage / bundle / "labels" / sub / f"{src.stem}.txt").write_text(remap_label(src.with_suffix(".txt"), names, to_id), encoding="utf-8")
        counts[bundle] = counts.get(bundle, 0) + 1
    print(f"셀찍힘 묶음 {counts} → {stage}")
    (a.work / "cd_site_map.json").write_text(json.dumps(site_map, ensure_ascii=False, indent=2), encoding="utf-8")
    out = a.work / "cd_datasets"
    blur = ["--fault-blur", "--fault-blur-ksize", str(a.blur_ksize), "--fault-blur-margin", a.blur_margin]
    run(a.builder / "cd_dataset_build.exe", ["--src", str(stage), "--dst", str(out), "--overwrite", *blur, *a.extra])


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("tool", choices=["sorting", "cell"])
    ap.add_argument("--data", required=True, type=Path)
    ap.add_argument("--builder", required=True, type=Path, help="sm_dataset_build.exe·cd_dataset_build.exe가 있는 폴더")
    ap.add_argument("--work", required=True, type=Path)
    ap.add_argument("--resize", default=None, help="소팅: 프레임을 WxH로 늘림 (가짜 데이터셋 전용)")
    ap.add_argument("--site-map", nargs="*", default=[], help='셀: 폴더 접두어=개소 (예: AU="Anode Cup Upper")')
    ap.add_argument("--blur-ksize", type=int, default=31, help="셀 Fault: 빌더 --fault-blur-ksize")
    ap.add_argument("--blur-margin", default="0,0", help="셀 Fault: 빌더 --fault-blur-margin")
    ap.add_argument("--extra", nargs=argparse.REMAINDER, default=[], help="빌더에 그대로 넘길 인자")
    a = ap.parse_args()
    a.work = a.work.resolve()
    a.work.mkdir(parents=True, exist_ok=True)
    (build_sorting if a.tool == "sorting" else build_cell)(a)


if __name__ == "__main__":
    main()
