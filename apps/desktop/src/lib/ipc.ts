// Tauri invoke 래퍼. 모든 DB·파일 접근은 Rust command를 거친다(설계 2장).
import { invoke } from "@tauri-apps/api/core";
import type { Profile } from "../profile/types";

export interface AppError {
  code: string;
  messageKo: string;
}

export function isAppError(e: unknown): e is AppError {
  return typeof e === "object" && e !== null && "code" in e && "messageKo" in e;
}

export function errorMessage(e: unknown): string {
  if (isAppError(e)) return e.messageKo;
  if (typeof e === "string") return e;
  return "알 수 없는 오류가 발생했습니다.";
}

export interface AppInfo {
  profile: Profile;
  dataRoot: string;
  version: string;
}

export interface Site {
  id: number;
  name: string;
  isBuiltin: boolean;
}

export interface BatchRow {
  id: number;
  name: string;
  sourceFolderName: string;
  siteName: string;
  memo: string;
  imageCount: number;
  savedCount: number;
  useTrainval: boolean;
  useTest: boolean;
  warpMode: "none" | "applied" | "as_is";
  createdAt: string;
}

export interface BatchDetail extends BatchRow {
  imagesDir: string;
}

export interface ImageRow {
  id: number;
  fileName: string;
  sortIndex: number;
  width: number;
  height: number;
  labelSaved: boolean;
  boxCount: number;
  labelError: string | null;
  /** 전체 추론 결과가 검토 대기 중 ("추론됨"). 미저장 이미지에만 */
  proposed: boolean;
}

export interface FolderScan {
  path: string;
  folderName: string;
  imageCount: number;
  labelFiles: number;
  labelInvalid: number;
  labelSkipped: number;
  classesMismatch: { folder: string[]; profile: string[] } | null;
  /** 고른 형식이 아닌 라벨 파일이 있으면 그 형식 이름 */
  otherLabelFormats: string[];
  /** 폴더 라벨을 통째로 가져오지 못한 이유 (COCO json이 여러 개 등) */
  labelError: string | null;
  excluded: { code: string; message: string } | null;
  firstImage: string | null;
}

/** 배치 생성 때 폴더 라벨 형식 (2026-12-10 피드백) */
export type LabelFormat = "yolo" | "voc" | "coco";

export type WarpMode = "none" | "as_is" | "applied";

export type Point = [number, number];

/** DS-03 [적용] 결과: 대표 이미지 파일명과 찍은 4점(대표 이미지 픽셀 좌표, 찍은 순서) */
export interface WarpSpec {
  reference: string;
  points: [Point, Point, Point, Point];
}

export interface WarpPreview {
  jpegBase64: string | null;
  outputW: number;
  outputH: number;
}

export interface CreateRequest {
  pressedTs: string;
  labelFormat: LabelFormat;
  rows: { path: string; siteName: string; memo: string; warpMode: WarpMode; warp: WarpSpec | null }[];
}

export interface CreateProgressEvent {
  jobId: number;
  done: number;
  total: number;
  batchName: string;
}

export interface CreateOutcome {
  created: string[];
  failed: { name: string; folderName: string; message: string }[];
  cancelled: boolean;
}

export interface CreateFinishedEvent {
  jobId: number;
  outcome: CreateOutcome | null;
  error: AppError | null;
}

/** 이미지 픽셀 좌표 박스 */
export interface PixelBox {
  classId: number;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
}

export interface LabelingSession {
  batch: BatchDetail;
  images: ImageRow[];
  imageId: number;
}

export interface ImageLabels {
  imageId: number;
  boxes: PixelBox[];
  saved: boolean;
  error: string | null;
  /** boxes가 전체 추론의 검토 대기 박스 */
  proposed: boolean;
}

export interface SaveResult {
  imageId: number;
  boxCount: number;
}

/** 모델 목록 항목: 경로는 받지 않는다 (11.2) */
export interface ModelEntry {
  id: string;
  label: string;
  trainedAt: string;
  source: "bundled" | "trained";
  description: string | null;
  /** 개소 전용 모델이면 개소 이름 */
  site: string | null;
}

export interface WorkerStatus {
  state: "starting" | "ready" | "failed";
  info: { torch?: string; cuda?: boolean; device?: string; gpu?: string } | null;
  reason: string | null;
}

export interface ModelState {
  selected: ModelEntry | null;
  load: "none" | "loading" | "ready" | "error";
  canInfer: boolean;
  reason: string | null;
  device: string | null;
  worker: WorkerStatus;
}

export interface InferBox extends PixelBox {
  score: number;
}

export interface InferResult {
  boxes: InferBox[];
  elapsedMs: number;
}

export interface InferBatchProgressEvent {
  jobId: number;
  done: number;
  total: number;
}

export interface InferBatchOutcome {
  total: number;
  done: number;
  withBoxes: number;
  boxCount: number;
  empty: number;
  skipped: { fileName: string; message: string }[];
  cancelled: boolean;
  current: { imageId: number; boxes: InferBox[] } | null;
}

export interface InferBatchFinishedEvent {
  jobId: number;
  outcome: InferBatchOutcome | null;
  error: AppError | null;
}

/** 첫 실행 바탕화면 바로가기 묻기: create = 새로 만들기, update = 옛 exe를 가리키는 바로가기 바꾸기 */
export interface ShortcutOffer {
  kind: "create" | "update";
  name: string;
}

export const EV_MODEL_STATE = "model-state";
export const EV_INFER_PROGRESS = "infer-batch-progress";
export const EV_INFER_FINISHED = "infer-batch-finished";
export const EV_CREATE_PROGRESS = "batch-create-progress";
export const EV_CREATE_FINISHED = "batch-create-finished";
export const EV_CLOSE_REQUESTED = "app-close-requested";

export const ipc = {
  frontendReady: () => invoke<void>("frontend_ready"),
  exitApp: () => invoke<void>("exit_app"),
  getShortcutOffer: () => invoke<ShortcutOffer | null>("get_shortcut_offer"),
  answerShortcutOffer: (accept: boolean) => invoke<void>("answer_shortcut_offer", { accept }),

  getAppInfo: () => invoke<AppInfo>("get_app_info"),
  listSites: () => invoke<Site[]>("list_sites"),
  listBatches: () => invoke<BatchRow[]>("list_batches"),
  getBatch: (batchId: number) => invoke<BatchDetail>("get_batch", { batchId }),
  setBatchUsage: (batchId: number, field: "trainval" | "test", value: boolean) =>
    invoke<void>("set_batch_usage", { batchId, field, value }),
  updateBatchMemo: (batchId: number, memo: string) => invoke<string>("update_batch_memo", { batchId, memo }),
  syncBatchLabels: (batchId: number, imageId?: number) =>
    invoke<number>("sync_batch_labels", { batchId, imageId: imageId ?? null }),
  listBatchImages: (batchId: number) => invoke<ImageRow[]>("list_batch_images", { batchId }),

  scanFolders: (paths: string[], labelFormat: LabelFormat) => invoke<FolderScan[]>("scan_folders", { paths, labelFormat }),
  proposeBatchNames: (pressedTs: string, count: number) =>
    invoke<string[]>("propose_batch_names", { pressedTs, count }),
  startCreateBatches: (req: CreateRequest) => invoke<number>("start_create_batches", { req }),
  cancelCreateBatches: (jobId: number) => invoke<boolean>("cancel_create_batches", { jobId }),
  listFolderImages: (path: string) => invoke<string[]>("list_folder_images", { path }),
  previewWarp: (imagePath: string, points: WarpSpec["points"]) =>
    invoke<WarpPreview>("preview_warp", { imagePath, points }),

  openLabeling: (batchId?: number, imageId?: number) =>
    invoke<LabelingSession | null>("open_labeling", { batchId: batchId ?? null, imageId: imageId ?? null }),
  loadLabels: (batchId: number, imageId: number) => invoke<ImageLabels>("load_labels", { batchId, imageId }),
  saveLabels: (batchId: number, imageId: number, boxes: PixelBox[]) =>
    invoke<SaveResult>("save_labels", { batchId, imageId, boxes }),

  listModels: () => invoke<ModelEntry[]>("list_models"),
  getModelState: () => invoke<ModelState>("get_model_state"),
  selectModel: (id: string | null) => invoke<ModelState>("select_model", { id }),
  inferImage: (batchId: number, imageId: number, boxes: PixelBox[]) =>
    invoke<InferResult>("infer_image", { batchId, imageId, boxes }),
  startInferBatch: (batchId: number, current: { imageId: number; boxes: PixelBox[] } | null) =>
    invoke<number>("start_infer_batch", { batchId, current }),
  cancelInferBatch: (jobId: number) => invoke<boolean>("cancel_infer_batch", { jobId }),

  listExamples: () => invoke<string[]>("list_examples"),
  openExamplesFolder: () => invoke<void>("open_examples_folder"),
};
