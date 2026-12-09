// IVS-LB-03 라벨링 예시 (설계 7.6): examples\ 이미지를 화면에 맞춰 크게 보여준다. 열 때마다 폴더를 다시 읽는다.
import { useEffect, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { errorMessage, ipc } from "../../lib/ipc";
import { toast } from "../../app/toast";
import { keyCode } from "../../lib/keys";

export function ExamplesOverlay({ onClose }: { onClose: () => void }) {
  const [files, setFiles] = useState<string[] | null>(null);
  const [idx, setIdx] = useState(0);

  useEffect(() => {
    ipc.listExamples().then(setFiles).catch((e) => {
      toast.error(errorMessage(e));
      setFiles([]);
    });
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      e.stopPropagation();
      if (keyCode(e) === "Escape") onClose();
      else if (files && files.length > 0) {
        if (keyCode(e) === "ArrowRight") setIdx((i) => (i + 1) % files.length);
        else if (keyCode(e) === "ArrowLeft") setIdx((i) => (i - 1 + files.length) % files.length);
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [files, onClose]);

  const openFolder = () => ipc.openExamplesFolder().catch((e) => toast.error(errorMessage(e)));
  const name = files?.[idx]?.split(/[\\/]/).pop() ?? "";

  return (
    <div className="examples-overlay">
      <div className="examples-head">
        <span className="examples-title">{files && files.length > 0 ? name : "라벨링 예시"}</span>
        <span className="examples-pos">{files && files.length > 0 ? `${idx + 1} / ${files.length}` : ""}</span>
        <button className="btn" onClick={openFolder}>
          예시 폴더 열기
        </button>
        <button className="icon-btn light" onClick={onClose} title="닫기 (Esc)">
          ✕
        </button>
      </div>
      {files === null ? null : files.length === 0 ? (
        <div className="examples-empty">
          <p>등록된 예시 이미지가 없습니다.</p>
          <button className="btn" onClick={openFolder}>
            예시 폴더 열기
          </button>
        </div>
      ) : (
        <div className="examples-body">
          <button className="nav-arrow" onClick={() => setIdx((i) => (i - 1 + files.length) % files.length)}>
            ‹
          </button>
          <img src={convertFileSrc(files[idx])} alt={name} />
          <button className="nav-arrow" onClick={() => setIdx((i) => (i + 1) % files.length)}>
            ›
          </button>
        </div>
      )}
    </div>
  );
}
