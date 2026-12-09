// 도구 프로파일 타입 (설계 4장). 값은 Rust get_app_info로 받는다(빌드 시 내장된 것).

export interface ClassDef {
  key: string;
  label: string;
  color: string;
}

export interface ModelDef {
  key: string;
  label: string;
  site?: string | null;
}

export interface WarpConfig {
  fitMargin: number;
  expand: boolean;
  keepOriginals: boolean;
  jpegQuality: number;
}

export interface FrameRules {
  autoExcludeOnTrain: boolean;
  exactlyOne: string[][];
  maxIou: { classes: string[]; max: number }[];
}

export interface Profile {
  tool: "sorting" | "cell";
  productName: string;
  identifier: string;
  imageExtensions: string[];
  /** siteColumn이 false면 개소 열을 숨기고 sites[0]을 쓴다 (없으면 true) */
  features: { warp4pt: boolean; siteColumn?: boolean };
  warp?: WarpConfig | null;
  classes: ClassDef[];
  sites: string[];
  models: ModelDef[];
  frameRules?: FrameRules | null;
}
