// 첫 실행 바탕화면 바로가기 묻기. 물어볼지는 Rust가 정한다(릴리스 배포 폴더에서만, exe 경로별 한 번).
import { useEffect, useState } from "react";
import { errorMessage, ipc, type ShortcutOffer } from "../lib/ipc";
import { toast } from "./toast";

export function ShortcutPrompt() {
  const [offer, setOffer] = useState<ShortcutOffer | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    ipc.getShortcutOffer().then(setOffer, () => {});
  }, []);

  if (!offer) return null;
  const update = offer.kind === "update";

  const answer = async (accept: boolean) => {
    setBusy(true);
    try {
      await ipc.answerShortcutOffer(accept);
      if (accept) toast.success(update ? "바탕화면 바로가기를 새 버전으로 바꿨습니다." : "바탕화면에 바로가기를 만들었습니다.");
    } catch (e) {
      toast.error(errorMessage(e));
    } finally {
      setOffer(null);
    }
  };

  return (
    <div className="modal-backdrop">
      <div className="modal shortcut-dialog" role="dialog" aria-labelledby="shortcut-title">
        <div className="modal-head">
          <h3 id="shortcut-title">바탕화면 바로가기</h3>
        </div>
        <div className="modal-body">
          <p>{update ? "바탕화면 바로가기를 새 버전으로 바꿀까요?" : "바탕화면에 바로가기를 만들까요?"}</p>
        </div>
        <div className="modal-foot">
          <button className="btn" onClick={() => answer(false)} disabled={busy}>
            {update ? "그대로 두기" : "만들지 않기"}
          </button>
          <button className="btn primary" onClick={() => answer(true)} disabled={busy} autoFocus>
            {update ? "바꾸기" : "만들기"}
          </button>
        </div>
      </div>
    </div>
  );
}
