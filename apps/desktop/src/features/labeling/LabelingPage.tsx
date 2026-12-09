// IVS-LB-01 라벨 편집 (설계 7.5)
import { useCallback, useEffect, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { useVirtualizer } from "@tanstack/react-virtual";
import { errorMessage, ipc, type ImageRow, type LabelingSession } from "../../lib/ipc";
import { formatCount, joinPath, stemOf } from "../../lib/text";
import { useProfile } from "../../profile/store";
import { useNav } from "../../app/store";
import { toast } from "../../app/toast";
import { keyCode } from "../../lib/keys";
import { BoxCanvas, type BoxCanvasHandle, type EditMode } from "../../canvas/BoxCanvas";
import type { Box, Point, Rect } from "../../canvas/geometry";
import { ClassPicker, ContextMenu } from "./ClassPicker";
import { ExamplesOverlay } from "./ExamplesOverlay";
import { ModelPicker, inferBlockReason, useModelState } from "./ModelPicker";
import { InferBatchDialog } from "./InferBatchDialog";
import type { InferBatchOutcome } from "../../lib/ipc";

interface Props {
  batchId?: number;
  imageId?: number;
}

interface Current {
  id: number;
  /** txt가 있지만 읽을 수 없음 */
  error: string | null;
}

type Picker = { kind: "new"; rect: Rect; pos: Point; initial: number } | { kind: "edit"; boxId: string; pos: Point; initial: number };

const newId = () => crypto.randomUUID();
/** 되돌리기(Ctrl+Z) 최대 단계. 이미지를 바꾸면 비운다 */
const UNDO_LIMIT = 100;
/** 직전 클래스 (화면을 다시 열어도 유지) */
let lastClassId = 0;

export function LabelingPage({ batchId, imageId }: Props) {
  const profile = useProfile();
  const classes = profile.classes;
  const navigate = useNav((s) => s.navigate);
  const setGuard = useNav((s) => s.setGuard);

  const [session, setSession] = useState<LabelingSession | null | undefined>(undefined);
  const [images, setImages] = useState<ImageRow[]>([]);
  const [current, setCurrent] = useState<Current | null>(null);
  const [boxes, setBoxesState] = useState<Box[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [mode, setMode] = useState<EditMode>("select");
  const [picker, setPicker] = useState<Picker | null>(null);
  const [menu, setMenu] = useState<{ boxId: string; pos: Point } | null>(null);
  const [busy, setBusy] = useState(false);
  const [showExamples, setShowExamples] = useState(false);
  const [inferring, setInferring] = useState(false);
  const [batchInfer, setBatchInfer] = useState(false);
  const modelState = useModelState((s) => s.state);
  const inferBlock = inferBlockReason(modelState, session?.batch.siteName);
  const canvasRef = useRef<BoxCanvasHandle>(null);

  // 자동 저장·단축키에서 최신 값을 읽기 위한 ref
  const sessionRef = useRef(session);
  sessionRef.current = session;
  const currentRef = useRef(current);
  currentRef.current = current;
  const boxesRef = useRef<Box[]>([]);
  const dirtyRef = useRef(false);
  const busyRef = useRef(false);
  /** 편집 전 박스 목록들 (Ctrl+Z) */
  const undoRef = useRef<Box[][]>([]);

  /** 박스 변경은 항상 이 함수로 (ref와 상태를 함께 갱신, 변경 표시). 편집이면 되돌리기 기록을 남긴다. */
  const setBoxes = useCallback((next: Box[], markDirty = true) => {
    if (markDirty) {
      undoRef.current.push(boxesRef.current);
      if (undoRef.current.length > UNDO_LIMIT) undoRef.current.shift();
      dirtyRef.current = true;
    }
    boxesRef.current = next;
    setBoxesState(next);
  }, []);

  /** Ctrl+Z: 직전 편집(추가·삭제·이동·크기·클래스 변경·추론 결과 추가)을 하나 되돌린다 */
  const undo = useCallback(() => {
    const prev = undoRef.current.pop();
    if (!prev) return;
    boxesRef.current = prev;
    setBoxesState(prev);
    dirtyRef.current = true;
    setSelectedId((s) => (s && prev.some((b) => b.id === s) ? s : null));
  }, []);

  const loadImage = useCallback(
    async (sess: LabelingSession, id: number) => {
      const res = await ipc.loadLabels(sess.batch.id, id);
      setBoxes(
        res.boxes.map((b) => ({ id: newId(), classId: b.classId, x1: b.x1, y1: b.y1, x2: b.x2, y2: b.y2, saved: res.saved })),
        false,
      );
      dirtyRef.current = false;
      undoRef.current = [];
      setCurrent({ id, error: res.error });
      setSelectedId(null);
      setPicker(null);
      setMenu(null);
      setImages((imgs) =>
        imgs.map((i) => (i.id === id ? { ...i, labelSaved: res.saved, boxCount: res.boxes.length, labelError: res.error, proposed: res.proposed } : i)),
      );
    },
    [setBoxes],
  );

  /**
   * 저장 (7.5 ⑥). force=false는 자동 저장:
   * 연 이미지는 떠날 때 항상 저장한다. 단, 읽을 수 없는 txt를 손대지 않고 떠나면 덮어쓰지 않는다.
   */
  const saveCurrent = useCallback(
    async (force: boolean): Promise<boolean> => {
      const sess = sessionRef.current;
      const cur = currentRef.current;
      if (!sess || !cur) return true;
      if (!force && cur.error && !dirtyRef.current) return true;
      try {
        const r = await ipc.saveLabels(
          sess.batch.id,
          cur.id,
          boxesRef.current.map((b) => ({ classId: b.classId, x1: b.x1, y1: b.y1, x2: b.x2, y2: b.y2 })),
        );
        setBoxes(
          boxesRef.current.map((b) => ({ ...b, saved: true })),
          false,
        );
        dirtyRef.current = false;
        setCurrent((c) => (c && c.id === cur.id ? { ...c, error: null } : c));
        setImages((imgs) =>
          imgs.map((i) => (i.id === cur.id ? { ...i, labelSaved: true, boxCount: r.boxCount, labelError: null, proposed: false } : i)),
        );
        return true;
      } catch (e) {
        toast.error(errorMessage(e));
        return false;
      }
    },
    [setBoxes],
  );

  // 진입 (7.5 ⑦)
  useEffect(() => {
    let alive = true;
    (async () => {
      try {
        const s = await ipc.openLabeling(batchId, imageId);
        if (!alive) return;
        setSession(s);
        if (s) {
          setImages(s.images);
          await loadImage(s, s.imageId);
        }
      } catch (e) {
        toast.error(errorMessage(e));
        if (alive) setSession(null);
      }
    })();
    return () => {
      alive = false;
    };
  }, [batchId, imageId, loadImage]);

  // 탭 이동·앱 종료 전 자동 저장
  useEffect(() => {
    setGuard("labeling", async () => {
      if (await saveCurrent(false)) return true;
      return window.confirm("라벨을 저장하지 못했습니다. 저장하지 않고 이동할까요?");
    });
    return () => setGuard("labeling", null);
  }, [setGuard, saveCurrent]);

  /** 다른 이미지로 이동: 자동 저장 후 이동, 저장 실패 시 머문다 */
  const goTo = useCallback(
    async (id: number) => {
      const sess = sessionRef.current;
      if (!sess || busyRef.current || currentRef.current?.id === id) return;
      busyRef.current = true;
      setBusy(true);
      try {
        if (await saveCurrent(false)) await loadImage(sess, id);
      } catch (e) {
        toast.error(errorMessage(e));
      } finally {
        busyRef.current = false;
        setBusy(false);
      }
    },
    [saveCurrent, loadImage],
  );

  const index = images.findIndex((i) => i.id === current?.id);
  const curImg = index >= 0 ? images[index] : undefined;
  const imageUrl = session && curImg ? convertFileSrc(joinPath(session.batch.imagesDir, curImg.fileName)) : null;

  const step = useCallback(
    (d: number) => {
      const i = index + d;
      if (i >= 0 && i < images.length) goTo(images[i].id);
    },
    [index, images, goTo],
  );

  const manualSave = useCallback(async () => {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    try {
      if (await saveCurrent(true)) toast.success("저장했습니다.");
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  }, [saveCurrent]);

  /** [모델 추론] (7.5 ⑤): 결과를 점선 박스로 추가한다. 여러 번 누르면 계속 추가된다(중복 제거 없음). */
  const inferCurrent = useCallback(async () => {
    const sess = sessionRef.current;
    const cur = currentRef.current;
    if (!sess || !cur) return;
    setInferring(true);
    try {
      const context = boxesRef.current.map((b) => ({ classId: b.classId, x1: b.x1, y1: b.y1, x2: b.x2, y2: b.y2 }));
      const r = await ipc.inferImage(sess.batch.id, cur.id, context);
      if (currentRef.current?.id !== cur.id) return; // 그 사이 다른 이미지로 이동
      if (r.boxes.length === 0) {
        toast.info("검출된 박스가 없습니다.");
        return;
      }
      const added: Box[] = r.boxes.map((b) => ({ id: newId(), classId: b.classId, x1: b.x1, y1: b.y1, x2: b.x2, y2: b.y2, saved: false }));
      setBoxes([...boxesRef.current, ...added]);
    } catch (e) {
      toast.error(errorMessage(e));
    } finally {
      setInferring(false);
    }
  }, [setBoxes]);

  /** 전체 추론이 끝나면: 파일 목록 상태를 다시 읽고, 지금 연 이미지의 결과는 점선 박스로 더한다 */
  const onBatchInferClose = useCallback(
    async (outcome: InferBatchOutcome | null, ran: boolean) => {
      setBatchInfer(false);
      const sess = sessionRef.current;
      if (!ran || !sess) return;
      const cur = outcome?.current;
      if (cur && cur.boxes.length > 0 && currentRef.current?.id === cur.imageId) {
        const added: Box[] = cur.boxes.map((b) => ({ id: newId(), classId: b.classId, x1: b.x1, y1: b.y1, x2: b.x2, y2: b.y2, saved: false }));
        setBoxes([...boxesRef.current, ...added]);
      }
      try {
        const fresh = await ipc.listBatchImages(sess.batch.id);
        const curId = currentRef.current?.id;
        // 연 이미지의 상태는 화면이 기준이다(아직 저장 전)
        setImages((old) => fresh.map((f) => (f.id === curId ? (old.find((o) => o.id === curId) ?? f) : f)));
      } catch (e) {
        toast.error(errorMessage(e));
      }
    },
    [setBoxes],
  );

  const deleteBox = useCallback(
    (id: string | null) => {
      if (!id) return;
      setBoxes(boxesRef.current.filter((b) => b.id !== id));
      setSelectedId((s) => (s === id ? null : s));
    },
    [setBoxes],
  );

  const openEditPicker = useCallback((boxId: string, pos: Point) => {
    const b = boxesRef.current.find((x) => x.id === boxId);
    if (b) setPicker({ kind: "edit", boxId, pos, initial: b.classId });
  }, []);

  const onPick = (classId: number) => {
    if (!picker) return;
    lastClassId = classId;
    if (picker.kind === "new") {
      const box: Box = { id: newId(), classId, saved: false, ...picker.rect };
      setBoxes([...boxesRef.current, box]);
      setSelectedId(box.id);
      setMode("select"); // labelImg: 박스를 만든 뒤 편집 모드로 돌아간다
    } else {
      setBoxes(boxesRef.current.map((b) => (b.id === picker.boxId ? { ...b, classId } : b)));
    }
    setPicker(null);
  };

  // 다음·이전 이미지 미리 로드 (전환 200ms 이내)
  useEffect(() => {
    if (!session) return;
    for (const i of [index - 1, index + 1]) {
      if (i >= 0 && i < images.length) new Image().src = convertFileSrc(joinPath(session.batch.imagesDir, images[i].fileName));
    }
  }, [session, images, index]);

  // 단축키 (7.5 ② 표). 한글 입력 상태에서도 동작하도록 물리 키(keyCode)로 판단한다.
  const keyRef = useRef<(e: KeyboardEvent) => void>(() => {});
  keyRef.current = (e: KeyboardEvent) => {
    if (picker || menu || showExamples || batchInfer) return;
    const t = e.target as HTMLElement;
    if (t && (t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.isContentEditable)) return;
    if (e.ctrlKey && keyCode(e) === "KeyS") {
      e.preventDefault();
      manualSave();
      return;
    }
    if (e.ctrlKey && !e.shiftKey && keyCode(e) === "KeyZ") {
      e.preventDefault();
      if (mode === "draw") setMode("select");
      undo();
      return;
    }
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    // 숫자 패드 Del(NumLock 꺼짐)도 삭제로 본다 (labelImg와 같음)
    const code = e.key === "Delete" ? "Delete" : keyCode(e);
    switch (code) {
      case "KeyW":
        setMode("draw");
        break;
      case "KeyA":
        step(-1);
        break;
      case "KeyD":
        step(1);
        break;
      case "Delete":
        deleteBox(selectedId);
        break;
      case "Escape":
        if (mode === "draw") setMode("select");
        else setSelectedId(null);
        break;
      default:
        return;
    }
    e.preventDefault();
  };
  useEffect(() => {
    const h = (e: KeyboardEvent) => keyRef.current(e);
    window.addEventListener("keydown", h);
    return () => window.removeEventListener("keydown", h);
  }, []);

  if (session === undefined) return <div className="placeholder">불러오는 중…</div>;
  if (session === null)
    return (
      <div className="page">
        <div className="breadcrumb">라벨링 › 편집</div>
        <div className="placeholder">데이터셋에서 배치를 선택하세요</div>
      </div>
    );

  const saved = images.filter((i) => i.labelSaved).length;
  const proposedCount = images.filter((i) => !i.labelSaved && i.proposed).length;
  /** 전체 추론 대상: 미저장이고 라벨 파일 오류가 없는 이미지 */
  const inferTargets = images.filter((i) => !i.labelSaved && !i.labelError).length;

  return (
    <div className="lb-page">
      {/* ① 상단 바 */}
      <div className="lb-top">
        <div className="lb-title">
          <button className="link" onClick={() => navigate({ tab: "dataset", view: "detail", batchId: session.batch.id })} title="배치 상세로">
            <span className="mono">{session.batch.name}</span>
          </button>
          <span className="sep">›</span>
          <span className="ellipsis" title={curImg?.fileName}>
            {curImg?.fileName ?? ""}
          </span>
        </div>
        <div className="lb-actions">
          <button className="btn" onClick={() => setShowExamples(true)} title="라벨링 예시">
            ?
          </button>
          {/* ⑤ 모델 선택·추론 */}
          <ModelPicker site={session.batch.siteName} />
          <button
            className="btn"
            onClick={inferCurrent}
            disabled={inferring || busy || !current || inferBlock !== null}
            title={inferBlock ?? "현재 이미지를 추론해 박스를 추가합니다"}
          >
            {inferring ? "추론 중" : "모델 추론"}
          </button>
          <button
            className="btn"
            onClick={() => setBatchInfer(true)}
            disabled={inferring || busy || !current || inferBlock !== null || inferTargets === 0}
            title={inferBlock ?? (inferTargets === 0 ? "저장하지 않은 이미지가 없습니다" : "저장하지 않은 이미지를 모두 추론합니다")}
          >
            전체 추론
          </button>
          <button className="btn primary" onClick={manualSave} disabled={busy || !current} title="저장 (Ctrl+S)">
            저장
          </button>
        </div>
      </div>

      <div className="lb-body">
        {/* 도구 */}
        <div className="lb-tools">
          <button className={`tool ${mode === "draw" ? "active" : ""}`} onClick={() => setMode("draw")} title="박스 그리기 (W)">
            박스
          </button>
          <button className={`tool ${mode === "select" ? "active" : ""}`} onClick={() => setMode("select")} title="선택·이동·크기 조절">
            선택
          </button>
          <div className="tool-sep" />
          <button className="tool" onClick={() => canvasRef.current?.zoomIn()} title="확대 (Ctrl+휠)">
            확대
          </button>
          <button className="tool" onClick={() => canvasRef.current?.zoomOut()} title="축소 (Ctrl+휠)">
            축소
          </button>
          <button className="tool" onClick={() => canvasRef.current?.fit()} title="창 맞춤">
            맞춤
          </button>
        </div>

        {/* ② 캔버스 */}
        <div className="lb-canvas">
          {current?.error && (
            <div className="lb-banner">라벨 파일을 읽을 수 없습니다 ({current.error}). 박스를 편집하거나 [저장]하면 새로 씁니다.</div>
          )}
          {curImg && (
            <BoxCanvas
              ref={canvasRef}
              imageUrl={imageUrl}
              imageWidth={curImg.width}
              imageHeight={curImg.height}
              boxes={boxes}
              selectedId={selectedId}
              mode={mode}
              classes={classes}
              pending={picker?.kind === "new" ? picker.rect : null}
              onSelect={setSelectedId}
              onDrawn={(rect, pos) => setPicker({ kind: "new", rect, pos, initial: lastClassId })}
              onBoxChange={(id, rect) => setBoxes(boxesRef.current.map((b) => (b.id === id ? { ...b, ...rect } : b)))}
              onEditClass={openEditPicker}
              onContextMenu={(boxId, pos) => setMenu({ boxId, pos })}
            />
          )}
        </div>

        <div className="lb-side">
          {/* ③ 박스 목록 */}
          <div className="side-section box-list">
            <div className="side-title">박스 목록 ({boxes.length})</div>
            <div className="side-scroll">
              {boxes.map((b, i) => {
                const c = classes[b.classId];
                return (
                  <div
                    key={b.id}
                    className={`box-item ${b.id === selectedId ? "selected" : ""}`}
                    onClick={() => setSelectedId(b.id)}
                    onDoubleClick={(e) => openEditPicker(b.id, { x: e.clientX, y: e.clientY })}
                    onContextMenu={(e) => {
                      e.preventDefault();
                      setSelectedId(b.id);
                      setMenu({ boxId: b.id, pos: { x: e.clientX, y: e.clientY } });
                    }}
                  >
                    <span className="box-no">{i + 1}</span>
                    <span className="swatch" style={{ background: c?.color }} />
                    <span>{c?.label ?? `#${b.classId}`}</span>
                    {!b.saved && <span className="muted small">미저장</span>}
                  </div>
                );
              })}
              {boxes.length === 0 && <div className="side-empty">박스가 없습니다</div>}
            </div>
          </div>

          {/* ④ 파일 목록 */}
          <div className="side-section file-list">
            <div className="side-title">
              파일 목록 ({formatCount(images.length)}) · 저장됨 {formatCount(saved)}
              {proposedCount > 0 && ` · 추론됨 ${formatCount(proposedCount)}`}
            </div>
            <FileList images={images} currentId={current?.id ?? null} onOpen={goTo} />
          </div>
        </div>
      </div>

      <div className="lb-foot">
        <button className="btn" onClick={() => step(-1)} disabled={busy || index <= 0} title="이전 (A)">
          이전
        </button>
        <span className="mono">
          {index + 1} / {formatCount(images.length)}
        </span>
        <button className="btn" onClick={() => step(1)} disabled={busy || index < 0 || index >= images.length - 1} title="다음 (D)">
          다음
        </button>
        <span className="foot-notice">편집은 오픈소스 labelImg(MIT) 기반입니다.</span>
      </div>

      {picker && (
        <ClassPicker
          classes={classes}
          initial={picker.initial}
          pos={picker.pos}
          onPick={onPick}
          onCancel={() => setPicker(null) /* 새 박스는 버린다 */}
        />
      )}
      {menu && (
        <ContextMenu
          pos={menu.pos}
          onClose={() => setMenu(null)}
          items={[
            { label: "클래스 변경", onClick: () => openEditPicker(menu.boxId, menu.pos) },
            { label: "삭제", onClick: () => deleteBox(menu.boxId), danger: true },
          ]}
        />
      )}
      {showExamples && <ExamplesOverlay onClose={() => setShowExamples(false)} />}
      {batchInfer && (
        <InferBatchDialog
          batchId={session.batch.id}
          modelLabel={modelState?.selected?.label ?? ""}
          targetCount={inferTargets}
          getCurrent={() =>
            currentRef.current
              ? {
                  imageId: currentRef.current.id,
                  boxes: boxesRef.current.map((b) => ({ classId: b.classId, x1: b.x1, y1: b.y1, x2: b.x2, y2: b.y2 })),
                }
              : null
          }
          onClose={onBatchInferClose}
        />
      )}
    </div>
  );
}

const ROW_H = 30;

function FileList({ images, currentId, onOpen }: { images: ImageRow[]; currentId: number | null; onOpen: (id: number) => void }) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const virt = useVirtualizer({ count: images.length, getScrollElement: () => scrollRef.current, estimateSize: () => ROW_H, overscan: 10 });
  const idx = images.findIndex((i) => i.id === currentId);

  // 현재 이미지가 바뀔 때만 보이게 스크롤한다(사용자 스크롤은 방해하지 않음)
  const virtRef = useRef(virt);
  virtRef.current = virt;
  useEffect(() => {
    if (idx >= 0) virtRef.current.scrollToIndex(idx, { align: "auto" });
  }, [idx]);

  return (
    <div className="side-scroll" ref={scrollRef}>
      <div style={{ height: virt.getTotalSize(), position: "relative" }}>
        {virt.getVirtualItems().map((v) => {
          const img = images[v.index];
          const cur = img.id === currentId;
          return (
            <div
              key={img.id}
              className={`file-item ${cur ? "current" : ""}`}
              style={{ transform: `translateY(${v.start}px)`, height: ROW_H }}
              onClick={() => onOpen(img.id)}
              title={img.labelError ? `라벨 오류: ${img.labelError}` : img.fileName}
            >
              <span className="ellipsis">{stemOf(img.fileName)}</span>
              {cur ? (
                <span className="badge working">작업 중</span>
              ) : img.labelSaved ? (
                <span className="badge saved">저장됨</span>
              ) : img.proposed ? (
                <span className="badge inferred" title="전체 추론 결과 — 열어서 확인하고 넘기면 저장됩니다">
                  추론됨
                </span>
              ) : null}
            </div>
          );
        })}
      </div>
    </div>
  );
}
