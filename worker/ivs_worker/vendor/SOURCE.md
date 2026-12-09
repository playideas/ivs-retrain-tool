# vendor — 현장 프로젝트 코드 (수정 금지)

| 파일 | 출처 | SHA-256 |
|---|---|---|
| `warp_by_polygon.py` | DeepSAD 레포 `src/tools/warp_by_polygon.py` (2026-12-09 사용자 제공) | `4e689eafe7a32b75c9ce6c83fa6cebbe991f833a09dfb7e0c610a519642369f4` |

- 설계 9장: 4점 보정은 이 파일을 **그대로** 쓴다. 고치지 말고, 현장 코드가 바뀌면 파일을 통째로 교체한다.
- worker는 `build_normalized_params`, `warp_image`, `order_points`, `imread`, `draw_quad`만 불러 쓴다(`ivs_worker/warp.py`).
- 교체 후 `worker/tests/test_warp.py`가 통과하는지 확인한다.
