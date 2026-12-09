// IVS-DS-03 4점 지정 팝업 (설계 7.3). 계산·미리보기는 worker의 warp_by_polygon.py가 한다(9장).
import { useCallback, useEffect, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { errorMessage, ipc, type FolderScan, type Point, type WarpSpec } from "../../lib/ipc";
import { keyCode } from "../../lib/keys";

export function baseName(p: string): string {
  return p.split(/[\\/]/).pop() ?? p;
}

/** 클릭 위치(화면) → 이미지 픽셀 좌표 */
function toImage(svg: SVGSVGElement, clientX: number, clientY: number, w: number, h: number): Point {
  const r = svg.getBoundingClientRect();
  const x = ((clientX - r.left) / r.width) * w;
  const y = ((clientY - r.top) / r.height) * h;
  return [Math.min(Math.max(x, 0), w), Math.min(Math.max(y, 0), h)];
}

interface Props {
  scan: FolderScan;
  /** 이미 [적용]한 값이 있으면 다시 열 때 복원 */
  initial: WarpSpec | null;
  onApply: (spec: WarpSpec) => void;
  onAsIs: () => void;
  onCancel: () => void;
}

export function WarpDialog({ scan, initial, onApply, onAsIs, onCancel }: Props) {
  const [images, setImages] = useState<string[]>([]);
  const [idx, setIdx] = useState(0);
  const [size, setSize] = useState<{ w: number; h: number } | null>(null);
  const [points, setPoints] = useState<Point[]>([]);
  const [preview, setPreview] = useState<{ url: string; w: number; h: number } | null>(null);
  const [previewErr, setPreviewErr] = useState<string | null>(null);
  const [previewing, setPreviewing] = useState(false);
  const [loadErr, setLoadErr] = useState<string | null>(null);
  const dragRef = useRef<number | null>(null);
  const svgRef = useRef<SVGSVGElement | null>(null);
  const seqRef = useRef(0);

  const hasLabels = scan.labelFiles + scan.labelInvalid + scan.labelSkipped > 0;
  const current = images[idx] ?? null;

  // 폴더 이미지 목록 (탐색기 이름순). 다시 열면 전에 고른 대표 이미지와 점을 복원한다.
  useEffect(() => {
    ipc
      .listFolderImages(scan.path)
      .then((list) => {
        setImages(list);
        if (initial) {
          const k = list.findIndex((p) => baseName(p) === initial.reference);
          if (k >= 0) {
            setIdx(k);
            setPoints(initial.points.map((p) => [p[0], p[1]] as Point));
          }
        }
      })
      .catch((e) => setLoadErr(errorMessage(e)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [scan.path]);

  const changeImage = (d: number) => {
    if (images.length === 0) return;
    setIdx((i) => (i + d + images.length) % images.length);
    setSize(null);
    setPoints([]);
  };

  // 4점이 다 찍히면 미리보기 (점을 끄는 동안에는 잠깐 기다렸다가)
  useEffect(() => {
    setPreviewErr(null);
    if (points.length < 4 || !current) {
      setPreview(null);
      return;
    }
    const seq = ++seqRef.current;
    const t = window.setTimeout(() => {
      setPreviewing(true);
      ipc
        .previewWarp(current, points as WarpSpec["points"])
        .then((r) => {
          if (seq !== seqRef.current) return;
          setPreview(r.jpegBase64 ? { url: `data:image/jpeg;base64,${r.jpegBase64}`, w: r.outputW, h: r.outputH } : null);
        })
        .catch((e) => {
          if (seq !== seqRef.current) return;
          setPreview(null);
          setPreviewErr(errorMessage(e));
        })
        .finally(() => {
          if (seq === seqRef.current) setPreviewing(false);
        });
    }, 150);
    return () => window.clearTimeout(t);
  }, [points, current]);

  const removeLast = useCallback(() => setPoints((ps) => ps.slice(0, -1)), []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const code = keyCode(e);
      if (code === "Backspace") {
        e.preventDefault();
        removeLast();
      } else if (code === "Escape") {
        e.preventDefault();
        onCancel();
      } else if (code === "ArrowLeft" || code === "ArrowRight") {
        e.preventDefault();
        changeImage(code === "ArrowLeft" ? -1 : 1);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  const onPointerDown = (e: React.PointerEvent<SVGSVGElement>) => {
    if (e.button !== 0 || !size || !svgRef.current) return;
    const hit = (e.target as Element).getAttribute("data-idx");
    if (hit !== null) {
      dragRef.current = Number(hit);
      svgRef.current.setPointerCapture(e.pointerId);
      return;
    }
    if (points.length >= 4) return;
    const p = toImage(svgRef.current, e.clientX, e.clientY, size.w, size.h);
    setPoints((ps) => [...ps, p]);
  };

  const onPointerMove = (e: React.PointerEvent<SVGSVGElement>) => {
    const k = dragRef.current;
    if (k === null || !size || !svgRef.current) return;
    const p = toImage(svgRef.current, e.clientX, e.clientY, size.w, size.h);
    setPoints((ps) => ps.map((q, i) => (i === k ? p : q)));
  };

  const onPointerUp = (e: React.PointerEvent<SVGSVGElement>) => {
    if (dragRef.current !== null) {
      dragRef.current = null;
      svgRef.current?.releasePointerCapture(e.pointerId);
    }
  };

  const canApply = !hasLabels && points.length === 4 && !!preview && !previewErr && !previewing;
  const r = size ? Math.max(size.w, size.h) / 110 : 6;

  return (
    <div className="modal-backdrop">
      <div className="modal warp-dialog">
        <div className="modal-head">
          <h3>4점 지정: {scan.folderName}</h3>
          <button className="icon-btn" onClick={onCancel} title="닫기">
            ✕
          </button>
        </div>

        <div className="modal-body">
          {hasLabels && (
            <div className="notice warn">
              이 폴더에는 라벨 파일(.txt)이 있습니다. 보정하면 박스 위치가 맞지 않게 되므로 [그대로 사용]만 고를 수 있습니다.
            </div>
          )}
          <div className="warp-panes">
            <section className="warp-pane">
              <div className="warp-pane-head">
                <span>원본 (대표 이미지)</span>
                <span className="warp-nav">
                  <button className="icon-btn" onClick={() => changeImage(-1)} disabled={images.length < 2} title="이전 이미지">
                    ‹
                  </button>
                  <span className="mono ellipsis" title={current ?? ""}>
                    {current ? `${baseName(current)} (${idx + 1}/${images.length})` : ""}
                  </span>
                  <button className="icon-btn" onClick={() => changeImage(1)} disabled={images.length < 2} title="다음 이미지">
                    ›
                  </button>
                </span>
              </div>
              <div className="warp-stage">
                {loadErr && <div className="warp-msg error">{loadErr}</div>}
                {current && (
                  <div className="warp-fit">
                    <img
                      key={current}
                      src={convertFileSrc(current)}
                      alt=""
                      draggable={false}
                      onLoad={(e) => setSize({ w: e.currentTarget.naturalWidth, h: e.currentTarget.naturalHeight })}
                      onError={() => setLoadErr("이미지를 열 수 없습니다.")}
                    />
                    {size && (
                      <svg
                        ref={svgRef}
                        className={`warp-overlay ${points.length < 4 ? "adding" : ""}`}
                        viewBox={`0 0 ${size.w} ${size.h}`}
                        preserveAspectRatio="none"
                        onPointerDown={onPointerDown}
                        onPointerMove={onPointerMove}
                        onPointerUp={onPointerUp}
                        onContextMenu={(e) => {
                          e.preventDefault();
                          removeLast();
                        }}
                      >
                        {points.length >= 2 && (
                          <polygon
                            points={points.map((p) => p.join(",")).join(" ")}
                            className={points.length === 4 ? "quad closed" : "quad"}
                            strokeWidth={r / 3}
                          />
                        )}
                        {points.map((p, i) => (
                          <g key={i}>
                            <circle cx={p[0]} cy={p[1]} r={r} data-idx={i} className="pt" strokeWidth={r / 4} />
                            <text x={p[0] + r * 1.3} y={p[1] - r * 1.3} fontSize={r * 2.6} className="pt-label">
                              {i + 1}
                            </text>
                          </g>
                        ))}
                      </svg>
                    )}
                  </div>
                )}
              </div>
              <div className="warp-hint">클릭: 점 추가 · 끌기: 점 옮기기 · Backspace/우클릭: 마지막 점 취소 · ‹ ›: 대표 이미지 바꾸기</div>
            </section>

            <section className="warp-pane">
              <div className="warp-pane-head">
                <span>지정 결과</span>
                {preview && (
                  <span className="mono muted">
                    {preview.w} × {preview.h}
                  </span>
                )}
              </div>
              <div className="warp-stage">
                {points.length < 4 ? (
                  <div className="warp-msg">팔레트 네 모서리를 찍으세요(순서 무관) · {points.length}/4</div>
                ) : previewErr ? (
                  <div className="warp-msg error">{previewErr}</div>
                ) : preview ? (
                  <div className="warp-fit">
                    <img src={preview.url} alt="" draggable={false} className={previewing ? "stale" : ""} />
                  </div>
                ) : (
                  <div className="warp-msg">미리보기를 만드는 중…</div>
                )}
              </div>
              <div className="warp-hint">파란 사각형이 보정 후 팔레트 위치입니다. 회전·반전은 보정하지 않습니다.</div>
            </section>
          </div>
        </div>

        <div className="modal-foot">
          <button className="btn" onClick={onCancel}>
            취소
          </button>
          <button className="btn" onClick={onAsIs} title="이미 보정된 이미지일 때">
            그대로 사용
          </button>
          <button
            className="btn primary"
            disabled={!canApply}
            onClick={() => current && onApply({ reference: baseName(current), points: points as WarpSpec["points"] })}
          >
            적용
          </button>
        </div>
      </div>
    </div>
  );
}
