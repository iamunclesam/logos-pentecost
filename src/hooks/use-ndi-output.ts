import { useEffect, useRef } from "react"
import { invoke } from "@tauri-apps/api/core"
import { listen } from "@tauri-apps/api/event"
import { useBroadcastStore } from "@/stores/broadcast-store"
import { renderVerse } from "@/lib/verse-renderer"
import type { BroadcastTheme, NdiSessionInfo, NdiSessionStatus, VerseRenderData } from "@/types"

type OutputId = "main" | "alt"

/**
 * Renders live verse + theme frames on an offscreen 2D canvas right inside the
 * main window and submits raw RGBA bytes over Tauri binary IPC to the real
 * Rust NDI runtime (`push_ndi_frame_raw`).
 *
 * Also reconciles active NDI sessions on boot and responds to `broadcast:output-ready`
 * from External Display windows so HDMI/projector outputs sync immediately.
 */
export function useNdiOutput() {
  const ndiMain = useBroadcastStore((s) => s.ndiSessions.main)
  const ndiAlt = useBroadcastStore((s) => s.ndiSessions.alt)
  const liveVerse = useBroadcastStore((s) => s.liveVerse)
  const themes = useBroadcastStore((s) => s.themes)
  const activeThemeId = useBroadcastStore((s) => s.activeThemeId)
  const altActiveThemeId = useBroadcastStore((s) => s.altActiveThemeId)
  const editingThemeId = useBroadcastStore((s) => s.editingThemeId)
  const draftTheme = useBroadcastStore((s) => s.draftTheme)

  const imageCacheRef = useRef<Map<string, HTMLImageElement>>(new Map())
  const canvasesRef = useRef<Record<OutputId, HTMLCanvasElement | null>>({
    main: null,
    alt: null,
  })
  const scaledCanvasesRef = useRef<Record<OutputId, HTMLCanvasElement | null>>({
    main: null,
    alt: null,
  })
  const pushingRef = useRef<Record<OutputId, boolean>>({
    main: false,
    alt: false,
  })
  const pendingRef = useRef<Record<OutputId, boolean>>({
    main: false,
    alt: false,
  })

  // On boot: reconcile any already-running Rust NDI sessions (e.g. after webview reload)
  // and listen for External Display window `broadcast:output-ready` handshakes.
  useEffect(() => {
    let cancelled = false

    const syncExistingNdi = async (outputId: OutputId) => {
      try {
        const status = await invoke<NdiSessionStatus | null>("get_ndi_status", { outputId })
        if (!cancelled && status?.active) {
          useBroadcastStore.getState().setNdiSession(outputId, status)
        }
      } catch {
        // Not running in Tauri or command unavailable
      }
    }

    void syncExistingNdi("main")
    void syncExistingNdi("alt")

    const unlistenPromise = listen<{ outputId?: string } | undefined>(
      "broadcast:output-ready",
      (event) => {
        if (cancelled) return
        const target = event.payload?.outputId === "alt" ? "alt" : "main"
        useBroadcastStore.getState().syncBroadcastOutputFor(target)
      },
    )

    return () => {
      cancelled = true
      void unlistenPromise.then((fn) => fn()).catch(() => {})
    }
  }, [])

  // Render & push a frame for a given outputId whenever its NDI session, verse, or theme changes.
  useEffect(() => {
    const pushForOutput = async (
      outputId: OutputId,
      session: NdiSessionInfo,
      theme: BroadcastTheme,
      verse: VerseRenderData | null,
    ) => {
      if (pushingRef.current[outputId]) {
        pendingRef.current[outputId] = true
        return
      }
      pushingRef.current[outputId] = true

      try {
        // Preload background image if needed, then re-render once loaded.
        const bg = theme.background
        if (bg.type === "image" && bg.image?.url && !imageCacheRef.current.has(bg.image.url)) {
          const url = bg.image.url
          const img = new Image()
          img.onload = () => {
            imageCacheRef.current.set(url, img)
            const currentSession = useBroadcastStore.getState().ndiSessions[outputId]
            if (currentSession) {
              const s = useBroadcastStore.getState()
              const currentTheme = resolveOutputTheme(s, outputId)
              if (currentTheme) {
                void pushForOutput(outputId, currentSession, currentTheme, s.liveVerse)
              }
            }
          }
          img.src = url
        }

        const renderCanvas =
          canvasesRef.current[outputId] ?? document.createElement("canvas")
        canvasesRef.current[outputId] = renderCanvas
        renderCanvas.width = theme.resolution.width
        renderCanvas.height = theme.resolution.height

        const renderCtx = renderCanvas.getContext("2d", { willReadFrequently: true })
        if (!renderCtx) return

        renderCtx.clearRect(0, 0, renderCanvas.width, renderCanvas.height)
        const metrics = renderVerse(renderCtx, theme, verse, {
          scale: 1,
          imageCache: imageCacheRef.current,
        })
        if (!metrics) {
          renderCtx.fillStyle = "#000"
          renderCtx.fillRect(0, 0, renderCanvas.width, renderCanvas.height)
        }

        const targetW = session.width
        const targetH = session.height
        let sourceCtx = renderCtx

        if (renderCanvas.width !== targetW || renderCanvas.height !== targetH) {
          const scaled =
            scaledCanvasesRef.current[outputId] ?? document.createElement("canvas")
          scaledCanvasesRef.current[outputId] = scaled
          scaled.width = targetW
          scaled.height = targetH
          const scaledCtx = scaled.getContext("2d", { willReadFrequently: true })
          if (!scaledCtx) return
          scaledCtx.clearRect(0, 0, targetW, targetH)
          scaledCtx.drawImage(renderCanvas, 0, 0, targetW, targetH)
          sourceCtx = scaledCtx
        }

        const imageData = sourceCtx.getImageData(0, 0, targetW, targetH)
        const bytes = new Uint8Array(
          imageData.data.buffer,
          imageData.data.byteOffset,
          imageData.data.byteLength,
        )

        await invoke("push_ndi_frame_raw", bytes, {
          headers: {
            "x-output-id": outputId,
            "x-width": String(targetW),
            "x-height": String(targetH),
          },
        })
      } catch (error) {
        console.warn(`[ndi-output:${outputId}] push_ndi_frame_raw failed`, error)
      } finally {
        pushingRef.current[outputId] = false
        if (pendingRef.current[outputId]) {
          pendingRef.current[outputId] = false
          const s = useBroadcastStore.getState()
          const latestSession = s.ndiSessions[outputId]
          const latestTheme = resolveOutputTheme(s, outputId)
          if (latestSession && latestTheme) {
            void pushForOutput(outputId, latestSession, latestTheme, s.liveVerse)
          }
        }
      }
    }

    const state = useBroadcastStore.getState()
    if (ndiMain) {
      const theme = resolveOutputTheme(state, "main")
      if (theme) void pushForOutput("main", ndiMain, theme, liveVerse)
    }
    if (ndiAlt) {
      const theme = resolveOutputTheme(state, "alt")
      if (theme) void pushForOutput("alt", ndiAlt, theme, liveVerse)
    }
  }, [
    ndiMain,
    ndiAlt,
    liveVerse,
    themes,
    activeThemeId,
    altActiveThemeId,
    editingThemeId,
    draftTheme,
  ])
}

function resolveOutputTheme(
  state: ReturnType<typeof useBroadcastStore.getState>,
  outputId: OutputId,
): BroadcastTheme | undefined {
  const targetThemeId = outputId === "alt" ? state.altActiveThemeId : state.activeThemeId
  if (state.draftTheme && state.editingThemeId === targetThemeId) {
    return state.draftTheme
  }
  return state.themes.find((t) => t.id === targetThemeId) ?? state.themes[0]
}

