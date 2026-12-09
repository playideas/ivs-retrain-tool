"""어댑터 고르기·판정 전용 모델·셀 바깥 블러·팔레트 크롭"""
import json
import tempfile
import unittest
from pathlib import Path

import numpy as np

from ivs_worker.infer import JudgeOnlyAdapter, ModelHost, make_adapter
from ivs_worker.infer.CellFault import Adapter as CellFault
from ivs_worker.infer.SortingCellOD import Adapter as SortingCellOD
from ivs_worker.infer.preprocess import blur_outside_cell, pallet_crop_rect
from ivs_worker.protocol import RpcError


class InferTest(unittest.TestCase):
    def test_adapter_selection(self):
        self.assertIsInstance(make_adapter({"format": "deepsad", "model_key": "CellAD"}), JudgeOnlyAdapter)
        self.assertIsInstance(make_adapter({"format": "efficientad", "model_key": "PalletAD"}), JudgeOnlyAdapter)
        self.assertIsInstance(make_adapter({"format": "ultralytics", "model_key": "Fault_Bottom", "adapter": "CellFault"}), CellFault)

    def test_judge_only_loads_without_infer(self):
        with tempfile.TemporaryDirectory() as t:
            d = Path(t)
            (d / "model.tar").write_bytes(b"x")
            (d / "meta.json").write_text(json.dumps({"id": "a", "format": "deepsad", "weights": "model.tar", "class_map": {"0": "OK", "1": "NG"}}))
            host = ModelHost()
            info = host.load({"model_dir": str(d)})
            self.assertFalse(info["can_infer"])
            self.assertEqual(info["reason"], "판정 전용 모델은 초도 라벨링에 쓸 수 없습니다.")
            self.assertEqual(info["output_classes"], ["NG", "OK"])

    def test_blur_outside_keeps_cell(self):
        rng = np.random.default_rng(0)
        img = rng.integers(0, 255, (100, 200, 3), dtype=np.uint8)
        out = blur_outside_cell(img, (50, 20, 90, 60), 15, (0.0, 0.0))
        np.testing.assert_array_equal(out[20:60, 50:90], img[20:60, 50:90])
        self.assertGreater(np.abs(out[:, :40].astype(int) - img[:, :40]).mean(), 10)

    def test_fault_needs_cell_box(self):
        a = CellFault()
        a.ksize, a.margin, a.cell_key = 15, (0.0, 0.0), "cell"
        with self.assertRaises(RpcError) as cm:
            a.infer("x.jpg", {"boxes": [{"class_key": "dent", "x1": 0, "y1": 0, "x2": 1, "y2": 1}]})
        self.assertIn("셀 박스가 없습니다", cm.exception.message_ko)

    def test_pallet_crop_rect_margin(self):
        # 720p: 마진 720 // 36 = 20 px, 프레임 밖은 자른다
        self.assertEqual(pallet_crop_rect((100.4, 50.5, 300.6, 700.0), 1280, 720), (80, 31, 321, 720))
        self.assertEqual(pallet_crop_rect((5, 5, 50, 50), 1280, 720), (0, 0, 70, 70))

    def test_sorting_cell_od_crops_and_shifts(self):
        import cv2

        a = SortingCellOD()
        seen = {}

        def fake_predict(img):
            seen["shape"] = img.shape
            return [{"class_key": "OK", "score": 0.9, "x1": 1.0, "y1": 2.0, "x2": 11.0, "y2": 12.0}]

        a._predict = fake_predict
        with tempfile.TemporaryDirectory() as t:
            path = str(Path(t) / "f.png")
            cv2.imwrite(path, np.zeros((720, 1280, 3), np.uint8))
            boxes = [{"class_key": "Pallet", "x1": 100, "y1": 100, "x2": 400, "y2": 300},
                     {"class_key": "OK", "x1": 0, "y1": 0, "x2": 5, "y2": 5}]
            out = a.infer(path, {"boxes": boxes})
        self.assertEqual(seen["shape"], (240, 340, 3))
        self.assertEqual((out[0]["x1"], out[0]["y1"], out[0]["x2"], out[0]["y2"]), (81.0, 82.0, 91.0, 92.0))

    def test_sorting_cell_od_needs_one_pallet(self):
        a = SortingCellOD()
        with self.assertRaises(RpcError) as cm:
            a.infer("x.jpg", {"boxes": []})
        self.assertIn("팔레트 박스가 없습니다", cm.exception.message_ko)
        with self.assertRaises(RpcError) as cm:
            a.infer("x.jpg", {"boxes": [{"class_key": "Blocked", "x1": 0, "y1": 0, "x2": 9, "y2": 9}]})
        self.assertIn("Blocked 프레임", cm.exception.message_ko)
        two = [{"class_key": k, "x1": 0, "y1": 0, "x2": 9, "y2": 9} for k in ("Base", "Dirty")]
        with self.assertRaises(RpcError) as cm:
            a.infer("x.jpg", {"boxes": two})
        self.assertIn("2개 이상", cm.exception.message_ko)


if __name__ == "__main__":
    unittest.main()
