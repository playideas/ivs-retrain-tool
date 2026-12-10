// IVS-DS-02 배치 생성 팝업 (설계 7.2)
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import {
  EV_CREATE_FINISHED,
  EV_CREATE_PROGRESS,
  errorMessage,
  ipc,
  type CreateFinishedEvent,
  type CreateProgressEvent,
  type FolderScan,
  type LabelFormat,
  type Site,
  type WarpMode,
  type WarpSpec,
} from "../../lib/ipc";
import { formatCount } from "../../lib/text";
import { useProfile } from "../../profile/store";
import { toast } from "../../app/toast";
import { MemoInput } from "./MemoInput";
import { WarpDialog } from "./WarpDialog";

interface Row {
  scan: FolderScan;
  site: string;
  memo: string;
  /** 4점 지정 결과. warp4pt가 꺼진 도구는 항상 none */
  warpMode: WarpMode | null;
  /** warpMode = applied일 때 DS-03에서 찍은 값 */
  warp: WarpSpec | null;
}

interface Job {
  done: number;
  total: number;
  cancelling: boolean;
}

/** 폴더 라벨 형식. txt 숫자만으로는 xyxy/xywh·픽셀/정규화를 가릴 수 없어 사용자가 고른다. */
const LABEL_FORMATS: { value: LabelFormat; label: string; hint: string }[] = [
  { value: "yolo", label: "YOLO (txt)", hint: "이미지와 같은 이름의 .txt — 한 줄에 클래스 번호, 중심 x, 중심 y, 폭, 높이 (이미지 크기로 나눈 0~1 값)" },
  { value: "voc", label: "Pascal VOC (xml)", hint: "이미지와 같은 이름의 .xml — 클래스 이름과 픽셀 좌표(xmin, ymin, xmax, ymax)" },
  { value: "coco", label: "COCO (json)", hint: "폴더 안의 COCO .json 파일 하나 — 클래스 이름과 픽셀 좌표(x, y, 폭, 높이)" },
];

export function CreateBatchDialog({ pressedTs, onClose }: { pressedTs: string; onClose: (changed: boolean) => void }) {
  const profile = useProfile();
  const warp4pt = profile.features.warp4pt;
  const siteCol = profile.features.siteColumn !== false;
  const [rows, setRows] = useState<Row[]>([]);
  const [names, setNames] = useState<string[]>([]);
  const [sites, setSites] = useState<Site[]>([]);
  const [memoAll, setMemoAll] = useState("");
  const [scanning, setScanning] = useState(false);
  const [dragOver, setDragOver] = useState(false);
  const [job, setJob] = useState<Job | null>(null);
  const [warpRow, setWarpRow] = useState<number | null>(null);
  const [labelFormat, setLabelFormat] = useState<LabelFormat>("yolo");
  const rowsRef = useRef<Row[]>([]);
  const jobIdRef = useRef<number | null>(null);
  rowsRef.current = rows;

  useEffect(() => {
    ipc.listSites().then(setSites).catch((e) => toast.error(errorMessage(e)));
  }, []);

  // 행 수가 바뀌면 이름을 다시 만든다(1개면 접미사 없음, 2개 이상이면 _1, _2…)
  useEffect(() => {
    if (rows.length === 0) {
      setNames([]);
      return;
    }
    ipc.proposeBatchNames(pressedTs, rows.length).then(setNames).catch((e) => toast.error(errorMessage(e)));
  }, [pressedTs, rows.length]);

  const addPaths = useCallback(
    async (paths: string[]) => {
      if (paths.length === 0) return;
      setScanning(true);
      try {
        const scans = await ipc.scanFolders(paths, labelFormat);
        const known = new Set(rowsRef.current.map((r) => r.scan.path.toLowerCase()));
        const added: Row[] = [];
        for (const s of scans) {
          if (s.excluded) {
            toast.error(`${s.folderName}: ${s.excluded.message} 목록에서 제외했습니다.`);
            continue;
          }
          const key = s.path.toLowerCase();
          if (known.has(key)) {
            toast.info(`${s.folderName}: 이미 추가된 폴더입니다.`);
            continue;
          }
          known.add(key);
          added.push({ scan: s, site: "", memo: "", warpMode: warp4pt ? null : "none", warp: null });
        }
        setRows((rs) => [...rs, ...added]);
      } catch (e) {
        toast.error(errorMessage(e));
      } finally {
        setScanning(false);
      }
    },
    [warp4pt, labelFormat],
  );

  // 라벨 형식을 바꾸면 이미 고른 폴더를 그 형식으로 다시 검사한다(개소·메모·4점은 그대로).
  const changeLabelFormat = async (f: LabelFormat) => {
    setLabelFormat(f);
    const cur = rowsRef.current;
    if (cur.length === 0) return;
    setScanning(true);
    try {
      const scans = await ipc.scanFolders(
        cur.map((r) => r.scan.path),
        f,
      );
      const byPath = new Map(scans.map((s) => [s.path.toLowerCase(), s]));
      setRows((rs) => rs.map((r) => ({ ...r, scan: byPath.get(r.scan.path.toLowerCase()) ?? r.scan })));
    } catch (e) {
      toast.error(errorMessage(e));
    } finally {
      setScanning(false);
    }
  };

  // 폴더 드래그 앤 드롭
  useEffect(() => {
    let un: UnlistenFn | undefined;
    getCurrentWebview()
      .onDragDropEvent((e) => {
        if (e.payload.type === "enter" || e.payload.type === "over") setDragOver(true);
        else if (e.payload.type === "leave") setDragOver(false);
        else if (e.payload.type === "drop") {
          setDragOver(false);
          if (!job && warpRow === null) addPaths(e.payload.paths);
        }
      })
      .then((u) => (un = u));
    return () => un?.();
  }, [addPaths, job, warpRow]);

  const pickFolders = async () => {
    const sel = await open({ directory: true, multiple: true, title: "폴더 선택" });
    if (!sel) return;
    addPaths(Array.isArray(sel) ? sel : [sel]);
  };

  const update = (i: number, patch: Partial<Row>) => setRows((rs) => rs.map((r, k) => (k === i ? { ...r, ...patch } : r)));

  const summary = useMemo(() => {
    const s = { images: 0, labels: 0, invalid: 0, skipped: 0 };
    for (const r of rows) {
      s.images += r.scan.imageCount;
      s.labels += r.scan.labelFiles;
      s.invalid += r.scan.labelInvalid;
      s.skipped += r.scan.labelSkipped;
    }
    return s;
  }, [rows]);

  const canCreate =
    !job && !scanning && rows.length > 0 && (!siteCol || rows.every((r) => r.site.trim() !== "")) && (!warp4pt || rows.every((r) => r.warpMode !== null));

  const create = async () => {
    const unlisten: UnlistenFn[] = [];
    const stop = () => unlisten.forEach((u) => u());
    try {
      setJob({ done: 0, total: summary.images, cancelling: false });
      unlisten.push(
        await listen<CreateProgressEvent>(EV_CREATE_PROGRESS, (e) =>
          setJob((j) => (j ? { ...j, done: e.payload.done, total: e.payload.total } : j)),
        ),
      );
      unlisten.push(
        await listen<CreateFinishedEvent>(EV_CREATE_FINISHED, (e) => {
          stop();
          finish(e.payload);
        }),
      );
      jobIdRef.current = await ipc.startCreateBatches({
        pressedTs,
        labelFormat,
        rows: rows.map((r) => ({
          path: r.scan.path,
          siteName: r.site,
          memo: r.memo,
          warpMode: r.warpMode ?? "none",
          warp: r.warpMode === "applied" ? r.warp : null,
        })),
      });
    } catch (e) {
      stop();
      setJob(null);
      toast.error(errorMessage(e));
    }
  };

  const finish = (ev: CreateFinishedEvent) => {
    jobIdRef.current = null;
    if (ev.error || !ev.outcome) {
      setJob(null);
      toast.error(ev.error?.messageKo ?? "배치 생성에 실패했습니다.");
      return;
    }
    const o = ev.outcome;
    for (const f of o.failed) toast.error(`${f.folderName}: ${f.message}`);
    if (o.created.length > 0) toast.success(`배치 ${o.created.length}개를 생성했습니다.`);
    if (o.cancelled) toast.info("배치 생성을 취소했습니다.");
    if (o.created.length === 0 && !o.cancelled) {
      setJob(null); // 모두 실패: 팝업을 열어 둔다
      return;
    }
    onClose(o.created.length > 0);
  };

  const cancel = async () => {
    if (jobIdRef.current === null) return;
    setJob((j) => (j ? { ...j, cancelling: true } : j));
    await ipc.cancelCreateBatches(jobIdRef.current);
  };

  const siteOptions = useMemo(() => {
    const names = new Set<string>([...profile.sites, ...sites.map((s) => s.name)]);
    return [...names];
  }, [profile.sites, sites]);

  return (
    <div className="modal-backdrop">
      <div className={`modal create-dialog ${dragOver ? "drag-over" : ""}`}>
        <div className="modal-head">
          <h3>배치 생성</h3>
          <button className="icon-btn" onClick={() => onClose(false)} disabled={!!job} title="닫기">
            ✕
          </button>
        </div>

        <div className="modal-body">
          <div className="dropzone" onClick={!job ? pickFolders : undefined}>
            {scanning ? "폴더를 확인하는 중…" : "이미지 폴더를 여기로 끌어다 놓거나 눌러서 선택하세요 (여러 개 가능)"}
          </div>

          <div className="label-format-row">
            <span>라벨 형식</span>
            {LABEL_FORMATS.map((f) => (
              <label key={f.value} title={f.hint}>
                <input
                  type="radio"
                  name="label-format"
                  checked={labelFormat === f.value}
                  disabled={!!job || scanning}
                  onChange={() => changeLabelFormat(f.value)}
                />
                {f.label}
              </label>
            ))}
            <span className="muted">{LABEL_FORMATS.find((f) => f.value === labelFormat)?.hint}</span>
          </div>

          <div className="row-between">
            <div className="summary">
              선택됨: 폴더 {formatCount(rows.length)}개 · 이미지 {formatCount(summary.images)}개 · 가져올 라벨 {formatCount(summary.labels)}개
              {summary.invalid > 0 && <span className="warn"> · 형식 오류로 빠진 라벨 {formatCount(summary.invalid)}개</span>}
              {summary.skipped > 0 && <span className="warn"> · 클래스 목록 불일치로 빠진 라벨 {formatCount(summary.skipped)}개</span>}
            </div>
            <div className="memo-all">
              <span>메모 전체 적용</span>
              <MemoInput value={memoAll} onChange={setMemoAll} placeholder="메모 (40자 이내)" showCount />
              <button className="btn" disabled={rows.length === 0 || !!job} onClick={() => setRows((rs) => rs.map((r) => ({ ...r, memo: memoAll })))}>
                적용
              </button>
            </div>
          </div>

          <div className="table-wrap dialog-table">
            <table className="table">
              <thead>
                <tr>
                  <th>배치 이름</th>
                  <th>원본 폴더명</th>
                  <th className="num">이미지 수</th>
                  {siteCol && <th>개소</th>}
                  <th>메모</th>
                  {warp4pt && <th className="center">4점</th>}
                  <th />
                </tr>
              </thead>
              <tbody>
                {rows.map((r, i) => (
                  <tr key={r.scan.path}>
                    <td className="mono">{names[i] ?? ""}</td>
                    <td className="folder-cell">
                      <span className="ellipsis" title={r.scan.path}>
                        {r.scan.folderName}
                      </span>
                      {r.scan.classesMismatch && (
                        <span
                          className="badge warn"
                          title={`폴더 classes.txt: ${r.scan.classesMismatch.folder.join(", ") || "(비어 있음)"}\n프로그램 클래스: ${r.scan.classesMismatch.profile.join(", ")}\n이 폴더의 라벨은 가져오지 않습니다.`}
                        >
                          클래스 목록 불일치
                        </span>
                      )}
                      {r.scan.labelError && (
                        <span className="badge warn" title={r.scan.labelError}>
                          라벨을 가져올 수 없음
                        </span>
                      )}
                      {r.scan.otherLabelFormats.length > 0 && (
                        <span
                          className="badge warn"
                          title={`이 폴더에 ${r.scan.otherLabelFormats.join(", ")} 라벨 파일이 있습니다.\n그 형식이 맞다면 위의 [라벨 형식]을 바꾸세요.`}
                        >
                          다른 형식 라벨 있음
                        </span>
                      )}
                    </td>
                    <td className="num">{formatCount(r.scan.imageCount)}</td>
                    {siteCol && (
                    <td>
                      <input
                        className="site-input"
                        list="site-options"
                        value={r.site}
                        placeholder="개소 선택·입력"
                        onChange={(e) => update(i, { site: e.target.value })}
                        disabled={!!job}
                      />
                    </td>
                    )}
                    <td>
                      <MemoInput value={r.memo} onChange={(v) => update(i, { memo: v })} disabled={!!job} />
                    </td>
                    {warp4pt && (
                      <td className="center">
                        <button
                          className={`btn small ${r.warpMode ? "done" : ""}`}
                          disabled={!!job}
                          title={r.warpMode === "applied" ? "4점 보정 적용 (눌러서 수정)" : r.warpMode === "as_is" ? "그대로 사용 (눌러서 수정)" : "4점 지정"}
                          onClick={() => setWarpRow(i)}
                        >
                          {r.warpMode ? "완료" : "지정"}
                        </button>
                      </td>
                    )}
                    <td className="center">
                      <button
                        className="icon-btn"
                        title="목록에서 빼기"
                        disabled={!!job}
                        onClick={() => setRows((rs) => rs.filter((_, k) => k !== i))}
                      >
                        ✕
                      </button>
                    </td>
                  </tr>
                ))}
                {rows.length === 0 && (
                  <tr>
                    <td colSpan={5 + (warp4pt ? 1 : 0) + (siteCol ? 1 : 0)} className="empty">
                      선택한 폴더가 없습니다.
                    </td>
                  </tr>
                )}
              </tbody>
            </table>
            <datalist id="site-options">
              {siteOptions.map((s) => (
                <option key={s} value={s} />
              ))}
            </datalist>
          </div>
        </div>

        <div className="modal-foot">
          {job ? (
            <div className="progress-line">
              <div className="progress">
                <div className="progress-bar" style={{ width: `${job.total ? (job.done / job.total) * 100 : 0}%` }} />
              </div>
              <span className="mono">
                {formatCount(job.done)} / {formatCount(job.total)}
              </span>
              <button className="btn" onClick={cancel} disabled={job.cancelling}>
                {job.cancelling ? "취소 중…" : "취소"}
              </button>
            </div>
          ) : (
            <>
              <button className="btn" onClick={() => onClose(false)}>
                닫기
              </button>
              <button className="btn primary" disabled={!canCreate} onClick={create}>
                생성
              </button>
            </>
          )}
        </div>
      </div>
      {warpRow !== null && rows[warpRow] && (
        <WarpDialog
          scan={rows[warpRow].scan}
          initial={rows[warpRow].warpMode === "applied" ? rows[warpRow].warp : null}
          onCancel={() => setWarpRow(null)}
          onAsIs={() => {
            update(warpRow, { warpMode: "as_is", warp: null });
            setWarpRow(null);
          }}
          onApply={(spec) => {
            update(warpRow, { warpMode: "applied", warp: spec });
            setWarpRow(null);
          }}
        />
      )}
    </div>
  );
}
