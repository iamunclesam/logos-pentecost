import { beforeEach, describe, expect, it, vi } from "vitest"

const emitToMock = vi.fn()

vi.mock("@tauri-apps/api/event", () => ({
  emitTo: emitToMock,
}))

describe("broadcast store sync", () => {
  beforeEach(async () => {
    emitToMock.mockReset()
    emitToMock.mockResolvedValue(undefined)
    vi.resetModules()
  })

  it("syncBroadcastOutput emits current theme and verse to broadcast window", async () => {
    const { useBroadcastStore } = await import("./broadcast-store")
    const theme = useBroadcastStore.getState().themes[0]
    useBroadcastStore.setState({
      activeThemeId: theme.id,
      liveVerse: {
      reference: "John 3:16",
        segments: [{ text: "For God so loved the world", verseNumber: 16 }],
      },
    })

    emitToMock.mockClear()
    useBroadcastStore.getState().syncBroadcastOutput()

    expect(emitToMock).toHaveBeenCalledTimes(2)
    expect(emitToMock).toHaveBeenCalledWith(
      "broadcast",
      "broadcast:verse-update",
      expect.objectContaining({
        theme: expect.objectContaining({ id: theme.id }),
        verse: expect.objectContaining({ reference: "John 3:16" }),
      }),
    )
    expect(emitToMock).toHaveBeenCalledWith(
      "broadcast-alt",
      "broadcast:verse-update",
      expect.objectContaining({
        theme: expect.objectContaining({ id: theme.id }),
        verse: expect.objectContaining({ reference: "John 3:16" }),
      }),
    )
  })

  it("setLiveVerse skips redundant state updates and IPC emits for equal verse data", async () => {
    const { useBroadcastStore } = await import("./broadcast-store")
    const listener = vi.fn()
    const unsubscribe = useBroadcastStore.subscribe(listener)

    const firstVerse = {
      reference: "Genesis 1:1 (KJV)",
      segments: [{ verseNumber: 1, text: "In the beginning God created the heaven and the earth." }],
    }
    const equalCopy = {
      reference: "Genesis 1:1 (KJV)",
      segments: [{ verseNumber: 1, text: "In the beginning God created the heaven and the earth." }],
    }

    useBroadcastStore.getState().setLiveVerse(firstVerse)
    expect(listener).toHaveBeenCalledTimes(1)
    expect(emitToMock).toHaveBeenCalledTimes(2)

    // Calling again with a new object reference that has identical content should be a no-op
    useBroadcastStore.getState().setLiveVerse(equalCopy)
    expect(listener).toHaveBeenCalledTimes(1)
    expect(emitToMock).toHaveBeenCalledTimes(2)

    // Changing back to null should update and emit
    useBroadcastStore.getState().setLiveVerse(null)
    expect(listener).toHaveBeenCalledTimes(2)
    expect(emitToMock).toHaveBeenCalledTimes(4)

    unsubscribe()
  })
})
