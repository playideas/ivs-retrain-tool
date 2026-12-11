"""학습 모드(ivs_worker.train) 단위 테스트: 학습 없이 변환·해석 부분만 본다.

실행 (worker 폴더): ..\\.venv\\Scripts\\python.exe -m unittest discover -s tests
"""
import io
import json
import tempfile
import unittest
from pathlib import Path

from ivs_worker.train import builder, cell, evaluate, yolo
from ivs_worker.train.report import Reporter, StopRequested, TrainError


class RemapTest(unittest.TestCase):
    def test_by_name(self):
        # 프로파일 순서 cell=0, dent=1 → 빌더 Cell=0, Fault=1. 범위 밖 번호는 버린다.
        text = "0 0.5 0.5 0.2 0.2\n1 0.1 0.1 0.05 0.05\n5 0.1 0.1 0.1 0.1\n"
        self.assertEqual(builder.remap_label(text, ["cell", "dent"], builder.CELL_BUILDER), "0 0.5 0.5 0.2 0.2\n1 0.1 0.1 0.05 0.05\n")
        # 순서가 다른 classes에서도 이름으로 맞춘다
        self.assertEqual(builder.remap_label("0 0.5 0.5 0.2 0.2\n", ["dent", "cell"], builder.CELL_BUILDER), "1 0.5 0.5 0.2 0.2\n")

    def test_malformed_kept_for_builder(self):
        # 형식이 깨진 줄은 빌더가 C0_malformed_line으로 잡도록 그대로 둔다
        self.assertEqual(builder.remap_label("0 0.5 0.5\n", ["cell", "dent"], builder.CELL_BUILDER), "0 0.5 0.5\n")
        self.assertEqual(builder.remap_label("", ["cell"], builder.CELL_BUILDER), "")


class ViolationTest(unittest.TestCase):
    def test_parse(self):
        out = "error: 2 label rule violation(s):\n  data/2026-12-10_101500/img 01.jpg: C1_multiple_cells\n  data/b2/x.png: C9_new_rule\n"
        idx = {"data/2026-12-10_101500/img 01.jpg": ("2026-12-10_101500", "img 01.jpg")}
        v = builder.violations(out, idx)
        self.assertEqual(v[0], {"batch": "2026-12-10_101500", "file": "img 01.jpg", "rule": "C1_multiple_cells", "text": "셀 박스가 2개 이상"})
        self.assertEqual(v[1]["rule"], "C9_new_rule")
        self.assertEqual(v[1]["text"], "C9_new_rule")


class StageTest(unittest.TestCase):
    """묶음 구성 = 원본 빌더 단위: 셀 OD는 배치마다 묶음, Fault OD는 묶음 하나에 배치별 하위 폴더"""

    def _batches(self, d: Path):
        out = []
        for name in ("2026-12-10_101500_1", "2026-12-10_101500_2"):
            img, lbl = d / name / "images", d / name / "labels"
            img.mkdir(parents=True)
            lbl.mkdir(parents=True)
            (img / "a.jpg").write_bytes(b"x")
            (lbl / "a.txt").write_text("0 0.5 0.5 0.2 0.2\n", encoding="utf-8")
            out.append({"name": name, "images_dir": str(img), "labels_dir": str(lbl), "images": [{"file": "a.jpg"}]})
        return out

    def test_cell_od_bundle_per_batch(self):
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            idx = builder.stage(self._batches(d), ["cell", "dent"], d / "src", Reporter(out=io.StringIO()), per_batch=True)
            self.assertTrue((d / "src" / "2026-12-10_101500_1" / "images" / "a.jpg").is_file())
            self.assertTrue((d / "src" / "2026-12-10_101500_2" / "labels" / "a.txt").is_file())
            self.assertEqual(idx["2026-12-10_101500_2/a.jpg"], ("2026-12-10_101500_2", "a.jpg"))

    def test_fault_one_bundle(self):
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            idx = builder.stage(self._batches(d), ["cell", "dent"], d / "src", Reporter(out=io.StringIO()), per_batch=False)
            self.assertTrue((d / "src" / "data" / "images" / "2026-12-10_101500_1" / "a.jpg").is_file())
            self.assertEqual(idx["data/2026-12-10_101500_1/a.jpg"], ("2026-12-10_101500_1", "a.jpg"))


class GtTest(unittest.TestCase):
    def test_read(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "a.txt"
            p.write_text("1 0.5 0.5 0.2 0.4\nbad line\n9 0.5 0.5 0.1 0.1\n", encoding="utf-8")
            gt = evaluate.read_gt(p, ["cell", "dent"], 100, 50)
            self.assertEqual(gt, [{"class_key": "dent", "x1": 40.0, "y1": 15.0, "x2": 60.0, "y2": 35.0}])
            self.assertEqual(evaluate.read_gt(Path(d) / "none.txt", ["cell"], 10, 10), [])


class ConfigTest(unittest.TestCase):
    def test_combos(self):
        self.assertEqual(yolo.combos({"sweep": {"batch": [8, 16], "weight_decay": [0.0005]}}),
                         [{"batch": 8, "weight_decay": 0.0005}, {"batch": 16, "weight_decay": 0.0005}])
        self.assertEqual(len(yolo.combos({})), 1)

    def test_meta_train_data(self):
        import datetime as dt

        job = {
            "tool": "cell", "model_key": "CellKFD", "model_label": "셀 검출 (KFD)", "sites": ["Bottom"], "run_id": 3,
            "train": {"pipeline": "cell_od", "base": "yolov8m.pt", "epochs": 1}, "training": {},
            "trainval_batches": [{"name": "b1", "site": "Bottom", "source_folder": "lot_0101", "images": [{"file": "a.jpg"}, {"file": "b.jpg"}]}],
            "test_batches": [{"name": "b2", "site": "Bottom", "images": [{"file": "c.jpg"}]}],
        }
        res = {"names": {0: "Cell"}, "combo": {}, "combos": [], "metrics": {}}
        meta = cell.make_meta(job, res, "cell_cellkfd_x", dt.datetime(2026, 12, 11, 10, 0, 0))
        self.assertEqual(meta["train_data"]["trainval"], [{"name": "b1", "source_folder": "lot_0101", "site": "Bottom", "images": 2}])
        self.assertEqual(meta["train_data"]["test"], [{"name": "b2", "source_folder": "", "site": "Bottom", "images": 1}])
        self.assertEqual(meta["train_batches"], ["b1"])

    def test_class_map(self):
        self.assertEqual(cell.class_map({0: "Fault"}), {"0": "dent"})
        self.assertEqual(cell.class_map({0: "Cell"}), {"0": "cell"})
        with self.assertRaises(TrainError):
            cell.class_map({0: "LargeFault"})


class ReporterTest(unittest.TestCase):
    def test_lines_and_stop(self):
        buf = io.StringIO()
        rep = Reporter(out=buf)
        rep.stage("train", epoch=1, epochs=2)
        self.assertEqual(json.loads(buf.getvalue()), {"status": "running", "stage": "train", "epoch": 1, "epochs": 2})
        with tempfile.TemporaryDirectory() as d:
            rep.output_dir = d
            rep.check_stop()
            (Path(d) / "STOP").write_text("")
            with self.assertRaises(StopRequested):
                rep.check_stop()


if __name__ == "__main__":
    unittest.main()
