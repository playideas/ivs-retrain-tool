"""warp.py가 vendor/warp_by_polygon.py를 직접 돌린 결과와 같은지 확인한다 (설계 M3 기준).

실행: worker 폴더에서  ..\\.venv\\Scripts\\python.exe -m unittest discover -s tests
"""
import itertools
import tempfile
import threading
import unittest
from pathlib import Path

import cv2
import numpy as np

from ivs_worker import warp
from ivs_worker.protocol import RpcError
from ivs_worker.vendor import warp_by_polygon as wbp

W, H = 640, 480
QUAD = np.array([[120.0, 90.0], [530.0, 70.0], [560.0, 400.0], [90.0, 420.0]])  # TL TR BR BL


def make_image(path: Path):
    rng = np.random.default_rng(0)
    img = rng.integers(0, 255, (H, W, 3), dtype=np.uint8)
    cv2.polylines(img, [np.int32(QUAD).reshape(-1, 1, 2)], True, (0, 255, 0), 3)
    ok, buf = cv2.imencode(path.suffix, img)
    assert ok
    buf.tofile(str(path))
    return img


class Job:
    def __init__(self):
        self.cancelled = threading.Event()


class WarpTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name) / "한글 폴더"
        self.dir.mkdir()
        self.ref = self.dir / "ref.png"
        self.img = make_image(self.ref)

    def tearDown(self):
        self.tmp.cleanup()

    def direct(self, expand=False, margin=0.02):
        m = None if expand else margin
        return wbp.build_normalized_params((W, H), QUAD, None, m, warn_clip=not expand)

    def test_params_match_direct_for_any_click_order(self):
        src, dst, scale = self.direct()
        for perm in itertools.permutations(range(4)):
            out = warp.preview({"image_path": str(self.ref), "points": QUAD[list(perm)].tolist(), "fit_margin": 0.02, "expand": False, "image": False})
            p = out["params"]
            np.testing.assert_allclose(p["src_normalized"], src, atol=1e-12)
            np.testing.assert_allclose(p["dst_normalized"], dst, atol=1e-12)
            self.assertEqual(p["fit_scale"], scale)
            self.assertEqual(p["reference"], "ref.png")
            self.assertEqual(p["reference_size"], [W, H])
            self.assertEqual(p["fit_margin"], 0.02)
            self.assertIs(p["expand"], False)
            self.assertEqual(out["output_size"], [W, H])
            self.assertIsNone(out["jpeg_base64"])

    def test_expand_params(self):
        src, dst, scale = self.direct(expand=True)
        out = warp.preview({"image_path": str(self.ref), "points": QUAD.tolist(), "fit_margin": 0.02, "expand": True, "image": True})
        np.testing.assert_allclose(out["params"]["dst_normalized"], dst, atol=1e-12)
        self.assertIsNone(out["params"]["fit_margin"])
        warped, _, _ = wbp.warp_image(self.img, src, dst, True)
        self.assertEqual(out["output_size"], [warped.shape[1], warped.shape[0]])
        self.assertTrue(out["jpeg_base64"])

    def test_apply_batch_pixels_match_direct(self):
        src, dst, _ = self.direct()
        p = warp.preview({"image_path": str(self.ref), "points": QUAD.tolist(), "fit_margin": 0.02, "expand": False, "image": False})["params"]
        out_png = self.dir / "out.png"
        events = []
        res = warp.apply_batch({"items": [{"src": str(self.ref), "dst": str(out_png)}], "params": p, "jpeg_quality": 95}, Job(), lambda **d: events.append(d))
        self.assertEqual(res, {"written": 1})
        self.assertEqual(events, [{"done": 1, "total": 1}])
        expected, _, _ = wbp.warp_image(wbp.imread(self.ref), src, dst, False)
        np.testing.assert_array_equal(wbp.imread(out_png), expected)

    def test_jpg_quality(self):
        p = warp.preview({"image_path": str(self.ref), "points": QUAD.tolist(), "fit_margin": 0.02, "expand": False, "image": False})["params"]
        out = self.dir / "out.jpg"
        warp.apply_batch({"items": [{"src": str(self.ref), "dst": str(out)}], "params": p, "jpeg_quality": 95}, Job(), lambda **d: None)
        src, dst, _ = self.direct()
        expected, _, _ = wbp.warp_image(self.img, src, dst, False)
        ok, buf = cv2.imencode(".jpg", expected, [cv2.IMWRITE_JPEG_QUALITY, 95])
        self.assertEqual(out.read_bytes(), buf.tobytes())

    def test_refuses_existing_dst(self):
        p = warp.preview({"image_path": str(self.ref), "points": QUAD.tolist(), "image": False})["params"]
        with self.assertRaises(RpcError) as cm:
            warp.apply_batch({"items": [{"src": str(self.ref), "dst": str(self.ref)}], "params": p}, Job(), lambda **d: None)
        self.assertEqual(cm.exception.code, "INVALID_PARAMS")

    def test_cancel(self):
        p = warp.preview({"image_path": str(self.ref), "points": QUAD.tolist(), "image": False})["params"]
        job = Job()
        items = [{"src": str(self.ref), "dst": str(self.dir / f"o{i}.png")} for i in range(5)]

        def emit(done, total):
            if done == 2:
                job.cancelled.set()

        with self.assertRaises(RpcError) as cm:
            warp.apply_batch({"items": items, "params": p}, job, emit)
        self.assertEqual(cm.exception.code, "CANCELLED")
        self.assertEqual(sorted(x.name for x in self.dir.glob("o*.png")), ["o0.png", "o1.png"])

    def test_degenerate_points_rejected(self):
        for pts in (
            [[0, 0], [100, 0], [200, 0], [100, 100]],  # 세 점이 한 직선
            [[10, 10], [10, 10], [200, 200], [10, 200]],  # 같은 점
        ):
            with self.assertRaises(RpcError) as cm:
                warp.preview({"image_path": str(self.ref), "points": pts, "image": False})
            self.assertEqual(cm.exception.message_ko, "팔레트 네 모서리를 다시 찍어 주세요.")

    def test_bad_points_and_missing_file(self):
        with self.assertRaises(RpcError) as cm:
            warp.preview({"image_path": str(self.ref), "points": [[1, 2]], "image": False})
        self.assertEqual(cm.exception.code, "INVALID_PARAMS")
        with self.assertRaises(RpcError) as cm:
            warp.preview({"image_path": str(self.dir / "없음.png"), "points": QUAD.tolist(), "image": False})
        self.assertEqual(cm.exception.code, "FILE_NOT_FOUND")


if __name__ == "__main__":
    unittest.main()
