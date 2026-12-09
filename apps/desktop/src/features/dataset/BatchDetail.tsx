// IVS-DS-04 배치 상세 (설계 7.4)
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { useVirtualizer } from "@tanstack/react-virtual";
import { errorMessage, ipc, type BatchDetail as Detail, type ImageRow } from "../../lib/ipc";
import { formatCount, joinPath, stemOf } from "../../lib/text";
import { useNav } from "../../app/store";
import { toast } from "../../app/toast";
import { MemoInput } from "./MemoInput";
import { useProfile } from "../../profile/store";

export function BatchDetail({ batchId }: { batchId: number }) {
  const navigate = useNav((s) => s.navigate);
  const siteCol = useProfile().features.siteColumn !== false;
  const [batch, setBatch] = useState<Detail | null>(null);
  const [images, setImages] = useState<ImageRow[] | null>(null);

  useEffect(() => {
    let alive = true;
    (async () => {
      try {
        // 들어올 때 라벨 동기화를 먼저 한다(8.6)
        await ipc.syncBatchLabels(batchId);
        const [b, imgs] = await Promise.all([ipc.getBatch(batchId), ipc.listBatchImages(batchId)]);
        if (alive) {
          setBatch(b);
          setImages(imgs);
        }
      } catch (e) {
        toast.error(errorMessage(e));
      }
    })();
    return () => {
      alive = false;
    };
  }, [batchId]);

  const toggle = async (field: "trainval" | "test") => {
    if (!batch) return;
    const key = field === "trainval" ? "useTrainval" : "useTest";
    const value = !batch[key];
    setBatch({ ...batch, [key]: value });
    try {
      await ipc.setBatchUsage(batch.id, field, value);
    } catch (e) {
      toast.error(errorMessage(e));
      setBatch((b) => (b ? { ...b, [key]: !value } : b));
    }
  };

  const saved = images?.filter((i) => i.labelSaved).length ?? 0;

  return (
    <div className="page detail-page">
      <div className="page-head">
        <div className="breadcrumb">
          <button className="link" onClick={() => navigate({ tab: "dataset", view: "list" })}>
            데이터셋
          </button>{" "}
          › 배치 상세
        </div>
      </div>
      {!batch ? (
        <div className="placeholder">불러오는 중…</div>
      ) : (
        <>
          <h2 className="section-title mono">{batch.name}</h2>
          <div className="info-grid">
            <label>원본 폴더명</label>
            <div className="ellipsis" title={batch.sourceFolderName}>
              {batch.sourceFolderName}
            </div>
            {siteCol && (
              <>
                <label>개소</label>
                <div>{batch.siteName}</div>
              </>
            )}
            <label>메모</label>
            <InlineMemo batchId={batch.id} value={batch.memo} onSaved={(memo) => setBatch({ ...batch, memo })} />
            <label>용도</label>
            <div className="usage">
              <label className="check">
                <input type="checkbox" checked={batch.useTrainval} onChange={() => toggle("trainval")} /> 학습·검증
              </label>
              <label className="check">
                <input type="checkbox" checked={batch.useTest} onChange={() => toggle("test")} /> 테스트
              </label>
            </div>
          </div>
          <div className="section-sub">
            이미지 ({formatCount(images?.length ?? 0)}) · 저장됨 {formatCount(saved)}
          </div>
          {images && (
            <ImageGrid
              images={images}
              imagesDir={batch.imagesDir}
              onOpen={(img) => navigate({ tab: "labeling", batchId: batch.id, imageId: img.id })}
            />
          )}
        </>
      )}
    </div>
  );
}

/** 메모 인라인 편집: 칸을 눌러 편집, Enter·포커스 아웃 저장, Esc 취소 */
function InlineMemo({ batchId, value, onSaved }: { batchId: number; value: string; onSaved: (v: string) => void }) {
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(value);
  const skipBlur = useRef(false);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (editing) inputRef.current?.focus();
  }, [editing]);

  const save = async () => {
    setEditing(false);
    if (draft === value) return;
    try {
      onSaved(await ipc.updateBatchMemo(batchId, draft));
    } catch (e) {
      toast.error(errorMessage(e));
      setDraft(value);
    }
  };

  if (!editing)
    return (
      <div
        className="inline-memo"
        title="눌러서 편집"
        onClick={() => {
          setDraft(value);
          setEditing(true);
        }}
      >
        {value || <span className="muted">메모 없음</span>}
      </div>
    );
  return (
    <MemoInput
      ref={inputRef}
      value={draft}
      onChange={setDraft}
      showCount
      onKeyDown={(e) => {
        if (e.nativeEvent.isComposing) return;
        if (e.key === "Enter") {
          skipBlur.current = true;
          save();
        } else if (e.key === "Escape") {
          skipBlur.current = true;
          setDraft(value);
          setEditing(false);
        }
      }}
      onBlur={() => {
        if (skipBlur.current) {
          skipBlur.current = false;
          return;
        }
        save();
      }}
    />
  );
}

const CARD_W = 180;
const CARD_H = 172;
const GAP = 12;

/** 탐색기 이름순 이미지 그리드 (가상 스크롤) */
function ImageGrid({ images, imagesDir, onOpen }: { images: ImageRow[]; imagesDir: string; onOpen: (img: ImageRow) => void }) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);

  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setWidth(el.clientWidth));
    ro.observe(el);
    setWidth(el.clientWidth);
    return () => ro.disconnect();
  }, []);

  const cols = Math.max(1, Math.floor((width - GAP) / (CARD_W + GAP)));
  const rowCount = Math.ceil(images.length / cols);
  const virt = useVirtualizer({
    count: rowCount,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => CARD_H + GAP,
    overscan: 3,
  });

  return (
    <div className="grid-scroll" ref={scrollRef}>
      <div style={{ height: virt.getTotalSize(), position: "relative" }}>
        {virt.getVirtualItems().map((vr) => (
          <div key={vr.key} className="grid-row" style={{ transform: `translateY(${vr.start}px)`, gap: GAP, paddingLeft: GAP }}>
            {images.slice(vr.index * cols, vr.index * cols + cols).map((img) => (
              <button
                key={img.id}
                className="thumb-card"
                style={{ width: CARD_W, height: CARD_H }}
                onClick={() => onOpen(img)}
                title={img.labelError ? `라벨 오류: ${img.labelError}` : img.fileName}
              >
                <div className="thumb">
                  <img src={convertFileSrc(joinPath(imagesDir, img.fileName))} loading="lazy" decoding="async" alt="" />
                </div>
                <div className="thumb-meta">
                  <span className="ellipsis">{stemOf(img.fileName)}</span>
                  {img.labelSaved && <span className="badge saved">저장됨</span>}
                  {!img.labelSaved && img.proposed && <span className="badge inferred">추론됨</span>}
                </div>
              </button>
            ))}
          </div>
        ))}
      </div>
    </div>
  );
}
