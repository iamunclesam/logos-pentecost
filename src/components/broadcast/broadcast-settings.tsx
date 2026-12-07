import { useState, useEffect, useCallback } from "react"
import { invoke } from "@tauri-apps/api/core"
import { availableMonitors, getAllWindows, type Monitor } from "@tauri-apps/api/window"
import { toast } from "sonner"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select"
import { Button } from "@/components/ui/button"

import { Input } from "@/components/ui/input"
import { Switch } from "@/components/ui/switch"
import { cn } from "@/lib/utils"
import { useBroadcastStore } from "@/stores"
import type {
  NdiAlphaMode,
  NdiAvailability,
  NdiFrameRate,
  NdiResolution,
  NdiSessionInfo,
  NdiSessionStatus,
  NdiStartRequest,
} from "@/types"
import {
  MonitorIcon,
  CastIcon,
  EyeIcon,
  EyeOffIcon,
  RefreshCwIcon,
  RadioIcon,
  AlertCircleIcon,
} from "lucide-react"

type OutputType = "display" | "ndi"

const NDI_RESOLUTION_OPTIONS: Array<{ value: NdiResolution; label: string }> = [
  { value: "r1080p", label: "1080p (1920×1080)" },
  { value: "r720p", label: "720p (1280×720)" },
  { value: "r4k", label: "4K (3840×2160)" },
]

const NDI_FRAME_RATE_OPTIONS: Array<{ value: NdiFrameRate; label: string }> = [
  { value: "fps24", label: "24 fps" },
  { value: "fps30", label: "30 fps" },
  { value: "fps60", label: "60 fps" },
]

const NDI_ALPHA_OPTIONS: Array<{ value: NdiAlphaMode; label: string }> = [
  { value: "noneOpaque", label: "None (Opaque)" },
  { value: "straightAlpha", label: "Straight Alpha" },
  { value: "premultipliedAlpha", label: "Premultiplied Alpha" },
]

function formatError(err: unknown): string {
  if (typeof err === "string") return err
  if (err instanceof Error) return err.message
  return String(err)
}

export function BroadcastSettings({
  open,
  onOpenChange,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
}) {
  const themes = useBroadcastStore((s) => s.themes)
  const activeThemeId = useBroadcastStore((s) => s.activeThemeId)
  const altActiveThemeId = useBroadcastStore((s) => s.altActiveThemeId)
  const mainNdiSession = useBroadcastStore((s) => s.ndiSessions.main)
  const altNdiSession = useBroadcastStore((s) => s.ndiSessions.alt)
  const ndiActive = mainNdiSession !== null
  const altNdiActive = altNdiSession !== null

  // Real native NDI SDK availability & live telemetry
  const [ndiAvailability, setNdiAvailability] = useState<NdiAvailability | null>(null)
  const [mainNdiStatus, setMainNdiStatus] = useState<NdiSessionStatus | null>(null)
  const [altNdiStatus, setAltNdiStatus] = useState<NdiSessionStatus | null>(null)
  const [mainError, setMainError] = useState<string | null>(null)
  const [altError, setAltError] = useState<string | null>(null)
  const [mainBusy, setMainBusy] = useState(false)
  const [altBusy, setAltBusy] = useState(false)

  // Main output state
  const [mainEnabled, setMainEnabled] = useState(true)
  const [mainThemeId, setMainThemeId] = useState(activeThemeId)
  const [outputType, setOutputType] = useState<OutputType>("ndi")
  const [monitors, setMonitors] = useState<Monitor[]>([])
  const [selectedMonitor, setSelectedMonitor] = useState("0")
  const [isPreviewOpen, setIsPreviewOpen] = useState(false)
  const [ndiSourceName, setNdiSourceName] = useState("Logos Output")
  const [ndiResolution, setNdiResolution] = useState<NdiResolution>("r1080p")
  const [ndiFrameRate, setNdiFrameRate] = useState<NdiFrameRate>("fps30")
  const [ndiAlphaMode, setNdiAlphaMode] = useState<NdiAlphaMode>("straightAlpha")
  const [refreshing, setRefreshing] = useState(false)

  // Alternate output state
  const [altEnabled, setAltEnabled] = useState(false)
  const [altThemeId, setAltThemeId] = useState(altActiveThemeId)
  const [altOutputType, setAltOutputType] = useState<OutputType>("ndi")
  const [altSelectedMonitor, setAltSelectedMonitor] = useState("0")
  const [altIsPreviewOpen, setAltIsPreviewOpen] = useState(false)
  const [altNdiSourceName, setAltNdiSourceName] = useState("Logos Alt")
  const [altNdiResolution, setAltNdiResolution] = useState<NdiResolution>("r1080p")
  const [altNdiFrameRate, setAltNdiFrameRate] = useState<NdiFrameRate>("fps30")
  const [altNdiAlphaMode, setAltNdiAlphaMode] = useState<NdiAlphaMode>("straightAlpha")

  const reconcilePreviewState = useCallback(async (outputId: "main" | "alt" = "main") => {
    const label = outputId === "alt" ? "broadcast-alt" : "broadcast"
    try {
      const windows = await getAllWindows()
      return windows.some((w) => w.label === label)
    } catch {
      return false
    }
  }, [])

  const fetchMonitors = useCallback(async () => {
    setRefreshing(true)
    try {
      const result = await availableMonitors()
      setMonitors(result)
      if (result.length > 0 && selectedMonitor === "0") {
        setSelectedMonitor("0")
      }
    } catch {
      setMonitors([])
    } finally {
      setRefreshing(false)
    }
  }, [selectedMonitor])

  const pollNdiStatus = useCallback(async () => {
    try {
      const [mainStatus, altStatus] = await Promise.all([
        invoke<NdiSessionStatus | null>("get_ndi_status", { outputId: "main" }),
        invoke<NdiSessionStatus | null>("get_ndi_status", { outputId: "alt" }),
      ])
      setMainNdiStatus(mainStatus)
      setAltNdiStatus(altStatus)

      const store = useBroadcastStore.getState()
      if (mainStatus?.active && !store.ndiSessions.main) {
        store.setNdiSession("main", mainStatus)
      } else if (!mainStatus?.active && store.ndiSessions.main) {
        store.setNdiSession("main", null)
      }
      if (altStatus?.active && !store.ndiSessions.alt) {
        store.setNdiSession("alt", altStatus)
      } else if (!altStatus?.active && store.ndiSessions.alt) {
        store.setNdiSession("alt", null)
      }
    } catch {
      // Ignore transient polling errors
    }
  }, [])

  useEffect(() => {
    if (!open) return
    void fetchMonitors()
    void pollNdiStatus()
    void reconcilePreviewState("main").then(setIsPreviewOpen)
    void reconcilePreviewState("alt").then(setAltIsPreviewOpen)

    void invoke<NdiAvailability>("check_ndi_availability")
      .then((avail) => setNdiAvailability(avail))
      .catch((err) =>
        setNdiAvailability({
          available: false,
          sdkVersion: null,
          libraryPath: null,
          error: formatError(err),
        }),
      )

    const intervalId = setInterval(() => {
      void pollNdiStatus()
      void reconcilePreviewState("main").then(setIsPreviewOpen)
      void reconcilePreviewState("alt").then(setAltIsPreviewOpen)
    }, 1000)

    return () => clearInterval(intervalId)
  }, [open, fetchMonitors, pollNdiStatus, reconcilePreviewState])

  // Sync theme selections with broadcast store
  useEffect(() => {
    setMainThemeId(activeThemeId)
  }, [activeThemeId])

  useEffect(() => {
    setAltThemeId(altActiveThemeId)
  }, [altActiveThemeId])

  const handleMainThemeChange = (id: string) => {
    setMainThemeId(id)
    useBroadcastStore.getState().setActiveTheme(id)
  }

  const handleTogglePreview = async () => {
    setMainError(null)
    try {
      if (isPreviewOpen) {
        await invoke("close_broadcast_window", { outputId: "main" })
        setIsPreviewOpen(await reconcilePreviewState("main"))
      } else {
        await invoke("open_broadcast_window", {
          outputId: "main",
          monitorIndex: Number(selectedMonitor),
        })
        const opened = await reconcilePreviewState("main")
        setIsPreviewOpen(opened)
        if (!opened) return
        useBroadcastStore.getState().syncBroadcastOutputFor("main")
        setTimeout(() => {
          useBroadcastStore.getState().syncBroadcastOutputFor("main")
        }, 250)
      }
    } catch (error) {
      const msg = formatError(error)
      setMainError(msg)
      toast.error("Failed to toggle display window", { description: msg })
    }
  }

  const handleToggleNdi = async () => {
    setMainError(null)
    setMainBusy(true)
    try {
      if (ndiActive) {
        await invoke("stop_ndi", { outputId: "main" })
        useBroadcastStore.getState().setNdiSession("main", null)
        setMainNdiStatus(null)
        toast.info("Main NDI output stopped")
      } else {
        const request: NdiStartRequest = {
          sourceName: ndiSourceName,
          resolution: ndiResolution,
          frameRate: ndiFrameRate,
          alphaMode: ndiAlphaMode,
        }
        const session = await invoke<NdiSessionInfo>("start_ndi", {
          outputId: "main",
          request,
        })
        useBroadcastStore.getState().setNdiSession("main", session)
        await pollNdiStatus()
        toast.success("NDI output started", {
          description: `Streaming as "${session.ndiFullName}" (${session.width}×${session.height} @ ${session.fps}fps)`,
        })
      }
    } catch (error) {
      const msg = formatError(error)
      setMainError(msg)
      useBroadcastStore.getState().setNdiSession("main", null)
      toast.error("Failed to start NDI", { description: msg })
    } finally {
      setMainBusy(false)
    }
  }

  const handleMainToggle = async (enabled: boolean) => {
    setMainEnabled(enabled)
    if (!enabled) {
      if (isPreviewOpen) {
        await invoke("close_broadcast_window", { outputId: "main" }).catch(() => {})
        setIsPreviewOpen(false)
      }
      if (ndiActive) {
        await invoke("stop_ndi", { outputId: "main" }).catch(() => {})
        useBroadcastStore.getState().setNdiSession("main", null)
        setMainNdiStatus(null)
      }
    }
  }

  // ── Alternate Output Handlers ──

  const handleAltThemeChange = (id: string) => {
    setAltThemeId(id)
    useBroadcastStore.getState().setAltActiveTheme(id)
  }

  const handleAltTogglePreview = async () => {
    setAltError(null)
    try {
      if (altIsPreviewOpen) {
        await invoke("close_broadcast_window", { outputId: "alt" })
        setAltIsPreviewOpen(await reconcilePreviewState("alt"))
      } else {
        await invoke("open_broadcast_window", {
          outputId: "alt",
          monitorIndex: Number(altSelectedMonitor),
        })
        const opened = await reconcilePreviewState("alt")
        setAltIsPreviewOpen(opened)
        if (!opened) return
        useBroadcastStore.getState().syncBroadcastOutputFor("alt")
        setTimeout(() => {
          useBroadcastStore.getState().syncBroadcastOutputFor("alt")
        }, 250)
      }
    } catch (error) {
      const msg = formatError(error)
      setAltError(msg)
      toast.error("Failed to toggle alt display window", { description: msg })
    }
  }

  const handleAltToggleNdi = async () => {
    setAltError(null)
    setAltBusy(true)
    try {
      if (altNdiActive) {
        await invoke("stop_ndi", { outputId: "alt" })
        useBroadcastStore.getState().setNdiSession("alt", null)
        setAltNdiStatus(null)
        toast.info("Alternate NDI output stopped")
      } else {
        const request: NdiStartRequest = {
          sourceName: altNdiSourceName,
          resolution: altNdiResolution,
          frameRate: altNdiFrameRate,
          alphaMode: altNdiAlphaMode,
        }
        const session = await invoke<NdiSessionInfo>("start_ndi", {
          outputId: "alt",
          request,
        })
        useBroadcastStore.getState().setNdiSession("alt", session)
        await pollNdiStatus()
        toast.success("Alternate NDI output started", {
          description: `Streaming as "${session.ndiFullName}" (${session.width}×${session.height} @ ${session.fps}fps)`,
        })
      }
    } catch (error) {
      const msg = formatError(error)
      setAltError(msg)
      useBroadcastStore.getState().setNdiSession("alt", null)
      toast.error("Failed to start Alternate NDI", { description: msg })
    } finally {
      setAltBusy(false)
    }
  }

  const handleAltToggle = async (enabled: boolean) => {
    setAltEnabled(enabled)
    if (!enabled) {
      if (altIsPreviewOpen) {
        await invoke("close_broadcast_window", { outputId: "alt" }).catch(() => {})
        setAltIsPreviewOpen(false)
      }
      if (altNdiActive) {
        await invoke("stop_ndi", { outputId: "alt" }).catch(() => {})
        useBroadcastStore.getState().setNdiSession("alt", null)
        setAltNdiStatus(null)
      }
    }
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-[720px] gap-4" showCloseButton={true}>
        <DialogHeader>
          <div className="flex items-center justify-between pr-6">
            <div>
              <DialogTitle>Broadcast</DialogTitle>
              <DialogDescription>
                Configure two independent outputs with different themes.
              </DialogDescription>
            </div>
            {ndiAvailability && (
              <span
                className={cn(
                  "rounded-full border px-2 py-0.5 text-[0.65rem] font-medium",
                  ndiAvailability.available
                    ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-400"
                    : "border-destructive/40 bg-destructive/10 text-destructive",
                )}
                title={ndiAvailability.libraryPath ?? ndiAvailability.error ?? undefined}
              >
                {ndiAvailability.available
                  ? ndiAvailability.sdkVersion?.split(" ").pop()
                    ? `NDI SDK ${ndiAvailability.sdkVersion.split(" ").pop()}`
                    : "NDI SDK Ready"
                  : "NDI Unavailable"}
              </span>
            )}
          </div>
        </DialogHeader>

        {ndiAvailability && !ndiAvailability.available && ndiAvailability.error && (
          <div className="flex items-start gap-2 rounded-md border border-destructive/40 bg-destructive/10 p-2.5 text-xs text-destructive">
            <AlertCircleIcon className="mt-0.5 size-3.5 shrink-0" />
            <span>{ndiAvailability.error}</span>
          </div>
        )}

        <div className="grid grid-cols-2 gap-4">
          {/* ── Main Output Card ── */}
          <div className="rounded-lg border border-border bg-card p-4 space-y-4">
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-2">
                <MonitorIcon className="size-4 text-muted-foreground" />
                <span className="text-sm font-medium">Main Output</span>
              </div>
              <div className="flex items-center gap-2">
                <span
                  className={cn(
                    "text-xs",
                    mainEnabled ? "text-foreground" : "text-muted-foreground",
                  )}
                >
                  {mainEnabled ? "On" : "Off"}
                </span>
                <Switch checked={mainEnabled} onCheckedChange={handleMainToggle} />
              </div>
            </div>

            <div className="space-y-1.5">
              <label className="text-xs text-muted-foreground">Theme</label>
              <Select value={mainThemeId} onValueChange={handleMainThemeChange}>
                <SelectTrigger className="w-full">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {themes.map((t) => (
                    <SelectItem key={t.id} value={t.id}>
                      {t.name}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>

            <div className="space-y-1.5">
              <label className="text-xs text-muted-foreground">Output Type</label>
              <div className="grid grid-cols-2 gap-1.5">
                <button
                  onClick={() => setOutputType("display")}
                  className={cn(
                    "flex items-center justify-center gap-1.5 rounded-md border px-3 py-2 text-xs font-medium transition-all",
                    outputType === "display"
                      ? "border-lime-500/50 bg-lime-500/15 text-lime-400"
                      : "border-border bg-background text-muted-foreground hover:text-foreground",
                  )}
                >
                  <MonitorIcon className="size-3.5" />
                  External Display
                </button>
                <button
                  onClick={() => setOutputType("ndi")}
                  className={cn(
                    "flex items-center justify-center gap-1.5 rounded-md border px-3 py-2 text-xs font-medium transition-all",
                    outputType === "ndi"
                      ? "border-lime-500/50 bg-lime-500/15 text-lime-400"
                      : "border-border bg-background text-muted-foreground hover:text-foreground",
                  )}
                >
                  <RadioIcon className="size-3.5" />
                  NDI
                </button>
              </div>
            </div>

            {outputType === "display" ? (
              <div className="space-y-3">
                <div className="space-y-1.5">
                  <div className="flex items-center justify-between">
                    <label className="text-xs text-muted-foreground">Target Monitor</label>
                    <Button
                      variant="ghost"
                      size="xs"
                      disabled={refreshing}
                      onClick={fetchMonitors}
                      className="h-5 gap-1 px-1.5 text-[0.625rem] text-muted-foreground"
                    >
                      <RefreshCwIcon className={cn("size-3", refreshing && "animate-spin")} />
                      Refresh
                    </Button>
                  </div>
                  <Select
                    value={selectedMonitor}
                    onValueChange={setSelectedMonitor}
                    disabled={monitors.length === 0}
                  >
                    <SelectTrigger className="w-full" disabled={monitors.length === 0}>
                      <SelectValue
                        placeholder={
                          monitors.length === 0 ? "No monitors detected" : "Select monitor"
                        }
                      />
                    </SelectTrigger>
                    <SelectContent>
                      {monitors.map((m, i) => (
                        <SelectItem key={i} value={String(i)}>
                          {m.name} ({m.size.width}&times;{m.size.height})
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </div>

                <Button
                  variant="outline"
                  size="sm"
                  className="w-full gap-1.5"
                  disabled={monitors.length === 0 || !mainEnabled}
                  onClick={handleTogglePreview}
                >
                  {isPreviewOpen ? (
                    <>
                      <EyeOffIcon className="size-3.5" />
                      Close Preview
                    </>
                  ) : (
                    <>
                      <EyeIcon className="size-3.5" />
                      Open Preview
                    </>
                  )}
                </Button>
              </div>
            ) : (
              <div className="space-y-3">
                <div className="grid grid-cols-2 gap-3">
                  <div className="space-y-1.5">
                    <label className="text-xs text-muted-foreground">Resolution</label>
                    <Select
                      value={ndiResolution}
                      disabled={ndiActive}
                      onValueChange={(value) => setNdiResolution(value as NdiResolution)}
                    >
                      <SelectTrigger className="w-full">
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        {NDI_RESOLUTION_OPTIONS.map((option) => (
                          <SelectItem key={option.value} value={option.value}>
                            {option.label}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  </div>

                  <div className="space-y-1.5">
                    <label className="text-xs text-muted-foreground">Frame Rate</label>
                    <Select
                      value={ndiFrameRate}
                      disabled={ndiActive}
                      onValueChange={(value) => setNdiFrameRate(value as NdiFrameRate)}
                    >
                      <SelectTrigger className="w-full">
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        {NDI_FRAME_RATE_OPTIONS.map((option) => (
                          <SelectItem key={option.value} value={option.value}>
                            {option.label}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  </div>
                </div>

                <div className="space-y-1.5">
                  <label className="text-xs text-muted-foreground">Alpha Channel</label>
                  <Select
                    value={ndiAlphaMode}
                    disabled={ndiActive}
                    onValueChange={(value) => setNdiAlphaMode(value as NdiAlphaMode)}
                  >
                    <SelectTrigger className="w-full">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      {NDI_ALPHA_OPTIONS.map((option) => (
                        <SelectItem key={option.value} value={option.value}>
                          {option.label}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </div>

                <div className="space-y-1.5">
                  <label className="text-xs text-muted-foreground">Source Name</label>
                  <Input
                    value={ndiSourceName}
                    disabled={ndiActive}
                    onChange={(e) => setNdiSourceName(e.target.value)}
                    placeholder="Logos Output"
                  />
                </div>

                <Button
                  variant="outline"
                  size="sm"
                  disabled={mainBusy || !mainEnabled || ndiAvailability?.available === false}
                  className={cn(
                    "w-full gap-1.5",
                    ndiActive &&
                      "border-emerald-500/50 bg-emerald-500/10 text-emerald-400 hover:bg-emerald-500/20 hover:text-emerald-400",
                  )}
                  onClick={handleToggleNdi}
                >
                  <CastIcon className="size-3.5" />
                  {ndiActive ? "Stop NDI" : "Start NDI"}
                </Button>

                {ndiActive && mainNdiStatus && (
                  <div className="rounded-md border border-emerald-500/30 bg-emerald-500/5 px-2.5 py-2 text-[0.7rem] space-y-1">
                    <div className="flex items-center gap-1.5 font-medium text-emerald-400">
                      <span className="size-1.5 rounded-full bg-emerald-400 animate-pulse" />
                      <span className="truncate" title={mainNdiStatus.ndiFullName}>
                        {mainNdiStatus.ndiFullName}
                      </span>
                    </div>
                    <div className="flex items-center justify-between text-muted-foreground">
                      <span>
                        {mainNdiStatus.connections}{" "}
                        {mainNdiStatus.connections === 1 ? "receiver" : "receivers"}
                      </span>
                      <span>{mainNdiStatus.framesSent.toLocaleString()} frames</span>
                    </div>
                  </div>
                )}

                {mainError && (
                  <p className="text-[0.7rem] text-destructive break-words">{mainError}</p>
                )}
              </div>
            )}
          </div>

          {/* ── Alternate Output Card ── */}
          <div className="rounded-lg border border-border bg-card p-4 space-y-4">
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-2">
                <CastIcon className="size-4 text-muted-foreground" />
                <span className="text-sm font-medium">Alternate Output</span>
              </div>
              <div className="flex items-center gap-2">
                <span
                  className={cn(
                    "text-xs",
                    altEnabled ? "text-foreground" : "text-muted-foreground",
                  )}
                >
                  {altEnabled ? "On" : "Off"}
                </span>
                <Switch checked={altEnabled} onCheckedChange={handleAltToggle} />
              </div>
            </div>

            <div className="space-y-1.5">
              <label className="text-xs text-muted-foreground">Theme</label>
              <Select value={altThemeId} onValueChange={handleAltThemeChange}>
                <SelectTrigger className="w-full">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {themes.map((t) => (
                    <SelectItem key={t.id} value={t.id}>
                      {t.name}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>

            <div className="space-y-1.5">
              <label className="text-xs text-muted-foreground">Output Type</label>
              <div className="grid grid-cols-2 gap-1.5">
                <button
                  onClick={() => setAltOutputType("display")}
                  className={cn(
                    "flex items-center justify-center gap-1.5 rounded-md border px-3 py-2 text-xs font-medium transition-all",
                    altOutputType === "display"
                      ? "border-lime-500/50 bg-lime-500/15 text-lime-400"
                      : "border-border bg-background text-muted-foreground hover:text-foreground",
                  )}
                >
                  <MonitorIcon className="size-3.5" />
                  External Display
                </button>
                <button
                  onClick={() => setAltOutputType("ndi")}
                  className={cn(
                    "flex items-center justify-center gap-1.5 rounded-md border px-3 py-2 text-xs font-medium transition-all",
                    altOutputType === "ndi"
                      ? "border-lime-500/50 bg-lime-500/15 text-lime-400"
                      : "border-border bg-background text-muted-foreground hover:text-foreground",
                  )}
                >
                  <RadioIcon className="size-3.5" />
                  NDI
                </button>
              </div>
            </div>

            {altOutputType === "display" ? (
              <div className="space-y-3">
                <div className="space-y-1.5">
                  <div className="flex items-center justify-between">
                    <label className="text-xs text-muted-foreground">Target Monitor</label>
                    <Button
                      variant="ghost"
                      size="xs"
                      disabled={refreshing}
                      onClick={fetchMonitors}
                      className="h-5 gap-1 px-1.5 text-[0.625rem] text-muted-foreground"
                    >
                      <RefreshCwIcon className={cn("size-3", refreshing && "animate-spin")} />
                      Refresh
                    </Button>
                  </div>
                  <Select
                    value={altSelectedMonitor}
                    onValueChange={setAltSelectedMonitor}
                    disabled={monitors.length === 0}
                  >
                    <SelectTrigger className="w-full" disabled={monitors.length === 0}>
                      <SelectValue
                        placeholder={
                          monitors.length === 0 ? "No monitors detected" : "Select monitor"
                        }
                      />
                    </SelectTrigger>
                    <SelectContent>
                      {monitors.map((m, i) => (
                        <SelectItem key={i} value={String(i)}>
                          {m.name} ({m.size.width}&times;{m.size.height})
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </div>
                <Button
                  variant="outline"
                  size="sm"
                  className="w-full gap-1.5"
                  disabled={monitors.length === 0 || !altEnabled}
                  onClick={handleAltTogglePreview}
                >
                  {altIsPreviewOpen ? (
                    <>
                      <EyeOffIcon className="size-3.5" />
                      Close Preview
                    </>
                  ) : (
                    <>
                      <EyeIcon className="size-3.5" />
                      Open Preview
                    </>
                  )}
                </Button>
              </div>
            ) : (
              <div className="space-y-3">
                <div className="grid grid-cols-2 gap-3">
                  <div className="space-y-1.5">
                    <label className="text-xs text-muted-foreground">Resolution</label>
                    <Select
                      value={altNdiResolution}
                      disabled={altNdiActive}
                      onValueChange={(v) => setAltNdiResolution(v as NdiResolution)}
                    >
                      <SelectTrigger className="w-full">
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        {NDI_RESOLUTION_OPTIONS.map((o) => (
                          <SelectItem key={o.value} value={o.value}>
                            {o.label}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  </div>
                  <div className="space-y-1.5">
                    <label className="text-xs text-muted-foreground">Frame Rate</label>
                    <Select
                      value={altNdiFrameRate}
                      disabled={altNdiActive}
                      onValueChange={(v) => setAltNdiFrameRate(v as NdiFrameRate)}
                    >
                      <SelectTrigger className="w-full">
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        {NDI_FRAME_RATE_OPTIONS.map((o) => (
                          <SelectItem key={o.value} value={o.value}>
                            {o.label}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  </div>
                </div>
                <div className="space-y-1.5">
                  <label className="text-xs text-muted-foreground">Alpha Channel</label>
                  <Select
                    value={altNdiAlphaMode}
                    disabled={altNdiActive}
                    onValueChange={(v) => setAltNdiAlphaMode(v as NdiAlphaMode)}
                  >
                    <SelectTrigger className="w-full">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      {NDI_ALPHA_OPTIONS.map((o) => (
                        <SelectItem key={o.value} value={o.value}>
                          {o.label}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </div>
                <div className="space-y-1.5">
                  <label className="text-xs text-muted-foreground">Source Name</label>
                  <Input
                    value={altNdiSourceName}
                    disabled={altNdiActive}
                    onChange={(e) => setAltNdiSourceName(e.target.value)}
                    placeholder="Logos Alt"
                  />
                </div>
                <Button
                  variant="outline"
                  size="sm"
                  disabled={altBusy || !altEnabled || ndiAvailability?.available === false}
                  className={cn(
                    "w-full gap-1.5",
                    altNdiActive &&
                      "border-emerald-500/50 bg-emerald-500/10 text-emerald-400 hover:bg-emerald-500/20 hover:text-emerald-400",
                  )}
                  onClick={handleAltToggleNdi}
                >
                  <CastIcon className="size-3.5" />
                  {altNdiActive ? "Stop NDI" : "Start NDI"}
                </Button>

                {altNdiActive && altNdiStatus && (
                  <div className="rounded-md border border-emerald-500/30 bg-emerald-500/5 px-2.5 py-2 text-[0.7rem] space-y-1">
                    <div className="flex items-center gap-1.5 font-medium text-emerald-400">
                      <span className="size-1.5 rounded-full bg-emerald-400 animate-pulse" />
                      <span className="truncate" title={altNdiStatus.ndiFullName}>
                        {altNdiStatus.ndiFullName}
                      </span>
                    </div>
                    <div className="flex items-center justify-between text-muted-foreground">
                      <span>
                        {altNdiStatus.connections}{" "}
                        {altNdiStatus.connections === 1 ? "receiver" : "receivers"}
                      </span>
                      <span>{altNdiStatus.framesSent.toLocaleString()} frames</span>
                    </div>
                  </div>
                )}

                {altError && (
                  <p className="text-[0.7rem] text-destructive break-words">{altError}</p>
                )}
              </div>
            )}
          </div>
        </div>
      </DialogContent>
    </Dialog>
  )
}
