// IVS-DS-01 데이터셋 목록 (설계 7.1)
import { useCallback, useEffect, useState } from "react";
import { errorMessage, ipc, type BatchRow } from "../../lib/ipc";
import { formatCount, nowBatchTs } from "../../lib/text";
import { useNav } from "../../app/store";
import { toast } from "../../app/toast";
import { CreateBatchDialog } from "./CreateBatchDialog";
import { useProfile } from "../../profile/store";

export function DatasetList() {
  const navigate = useNav((s) => s.navigate);
  const siteCol = useProfile().features.siteColumn !== false;
  const [rows, setRows] = useState<BatchRow[] | null>(null);
  const [createTs, setCreateTs] = useState<string | null>(null);

  const reload = useCallback(() => {
    ipc.listBatches().then(setRows).catch((e) => toast.error(errorMessage(e)));
  }, []);
  useEffect(reload, [reload]);

  const toggle = async (row: BatchRow, field: "trainval" | "test") => {
    const key = field === "trainval" ? "useTrainval" : "useTest";
    const value = !row[key];
    setRows((rs) => rs?.map((r) => (r.id === row.id ? { ...r, [key]: value } : r)) ?? rs);
    try {
      await ipc.setBatchUsage(row.id, field, value);
    } catch (e) {
      toast.error(errorMessage(e));
      setRows((rs) => rs?.map((r) => (r.id === row.id ? { ...r, [key]: !value } : r)) ?? rs);
    }
  };

  return (
    <div className="page">
      <div className="page-head">
        <div className="breadcrumb">데이터셋 › 목록</div>
        {/* 배치 이름은 [배치 생성]을 누른 시각으로 정한다(7.2) */}
        <button className="btn primary" onClick={() => setCreateTs(nowBatchTs())}>
          배치 생성
        </button>
      </div>
      <h2 className="section-title">배치 목록 ({rows ? formatCount(rows.length) : "-"})</h2>
      <div className="table-wrap">
        <table className="table batch-table">
          <thead>
            <tr>
              <th>배치 이름</th>
              <th>원본 폴더명</th>
              {siteCol && <th className="col-site">개소</th>}
              <th>메모</th>
              <th className="num">이미지 수</th>
              <th className="center">학습·검증</th>
              <th className="center">테스트</th>
            </tr>
          </thead>
          <tbody>
            {rows?.map((r) => (
              <tr key={r.id} className="clickable" onClick={() => navigate({ tab: "dataset", view: "detail", batchId: r.id })}>
                <td className="mono">{r.name}</td>
                <td className="ellipsis" title={r.sourceFolderName}>
                  {r.sourceFolderName}
                </td>
                {siteCol && <td>{r.siteName}</td>}
                <td className="ellipsis" title={r.memo}>
                  {r.memo}
                </td>
                <td className="num">{formatCount(r.imageCount)}</td>
                <td className="center" onClick={(e) => e.stopPropagation()}>
                  <input type="checkbox" checked={r.useTrainval} onChange={() => toggle(r, "trainval")} />
                </td>
                <td className="center" onClick={(e) => e.stopPropagation()}>
                  <input type="checkbox" checked={r.useTest} onChange={() => toggle(r, "test")} />
                </td>
              </tr>
            ))}
            {rows?.length === 0 && (
              <tr>
                <td colSpan={siteCol ? 7 : 6} className="empty">
                  배치가 없습니다. [배치 생성]으로 이미지 폴더를 추가하세요.
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>
      {createTs && (
        <CreateBatchDialog
          pressedTs={createTs}
          onClose={(changed) => {
            setCreateTs(null);
            if (changed) reload();
          }}
        />
      )}
    </div>
  );
}
