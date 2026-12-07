export type NdiResolution = "r720p" | "r1080p" | "r4k"
export type NdiFrameRate = "fps24" | "fps30" | "fps60"
export type NdiAlphaMode = "noneOpaque" | "straightAlpha" | "premultipliedAlpha"

export interface NdiStartRequest {
  sourceName: string
  resolution: NdiResolution
  frameRate: NdiFrameRate
  alphaMode: NdiAlphaMode
}

export interface NdiSessionInfo {
  sourceName: string
  ndiFullName: string
  sdkVersion: string
  resolution: NdiResolution
  frameRate: NdiFrameRate
  alphaMode: NdiAlphaMode
  width: number
  height: number
  fps: number
}

export interface NdiSessionStatus extends NdiSessionInfo {
  active: boolean
  framesSent: number
  connections: number
}

export interface NdiAvailability {
  available: boolean
  sdkVersion: string | null
  libraryPath: string | null
  error: string | null
}

export interface NdiFrameRequest {
  outputId: string
  width: number
  height: number
  rgbaBase64: string
}

export interface NdiConfigEventPayload {
  active: boolean
  fps: number
  width: number
  height: number
}
