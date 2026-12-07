/**
 * Stub for @tauri-apps/api/core (and /tauri) — used when running in
 * a plain browser / Vite dev server without the Tauri desktop shell.
 */
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks"
import type { Translation, Book } from "@/types"

function isTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window && !("__IS_BROWSER_STUB__" in window)
}

if (typeof window !== "undefined" && !isTauri()) {
  ;(window as unknown as { __IS_BROWSER_STUB__: boolean }).__IS_BROWSER_STUB__ = true
  mockWindows("main")

  const DEFAULT_TRANSLATIONS: Translation[] = [
    { id: 1, abbreviation: "KJV", title: "King James Version", language: "en", is_copyrighted: false, is_downloaded: true },
    { id: 2, abbreviation: "NIV", title: "New International Version", language: "en", is_copyrighted: false, is_downloaded: true },
    { id: 3, abbreviation: "ESV", title: "English Standard Version", language: "en", is_copyrighted: false, is_downloaded: true },
    { id: 4, abbreviation: "NASB", title: "New American Standard Bible", language: "en", is_copyrighted: false, is_downloaded: true },
    { id: 5, abbreviation: "NKJV", title: "New King James Version", language: "en", is_copyrighted: false, is_downloaded: true },
    { id: 6, abbreviation: "NLT", title: "New Living Translation", language: "en", is_copyrighted: false, is_downloaded: true },
    { id: 7, abbreviation: "AMP", title: "Amplified Bible", language: "en", is_copyrighted: false, is_downloaded: true },
  ]

  const BIBLE_BOOKS = [
    [1, "Genesis", "Gen", "OT"],
    [2, "Exodus", "Exod", "OT"],
    [3, "Leviticus", "Lev", "OT"],
    [4, "Numbers", "Num", "OT"],
    [5, "Deuteronomy", "Deut", "OT"],
    [6, "Joshua", "Josh", "OT"],
    [7, "Judges", "Judg", "OT"],
    [8, "Ruth", "Ruth", "OT"],
    [9, "I Samuel", "I Sa", "OT"],
    [10, "II Samuel", "II S", "OT"],
    [11, "I Kings", "I Ki", "OT"],
    [12, "II Kings", "II K", "OT"],
    [13, "I Chronicles", "I Ch", "OT"],
    [14, "II Chronicles", "II C", "OT"],
    [15, "Ezra", "Ezra", "OT"],
    [16, "Nehemiah", "Neh", "OT"],
    [17, "Esther", "Esth", "OT"],
    [18, "Job", "Job", "OT"],
    [19, "Psalms", "Ps", "OT"],
    [20, "Proverbs", "Prov", "OT"],
    [21, "Ecclesiastes", "Eccl", "OT"],
    [22, "Song of Solomon", "Song", "OT"],
    [23, "Isaiah", "Isa", "OT"],
    [24, "Jeremiah", "Jer", "OT"],
    [25, "Lamentations", "Lam", "OT"],
    [26, "Ezekiel", "Ezek", "OT"],
    [27, "Daniel", "Dan", "OT"],
    [28, "Hosea", "Hos", "OT"],
    [29, "Joel", "Joel", "OT"],
    [30, "Amos", "Amos", "OT"],
    [31, "Obadiah", "Obad", "OT"],
    [32, "Jonah", "Jonah", "OT"],
    [33, "Micah", "Mic", "OT"],
    [34, "Nahum", "Nah", "OT"],
    [35, "Habakkuk", "Hab", "OT"],
    [36, "Zephaniah", "Zeph", "OT"],
    [37, "Haggai", "Hag", "OT"],
    [38, "Zechariah", "Zech", "OT"],
    [39, "Malachi", "Mal", "OT"],
    [40, "Matthew", "Matt", "NT"],
    [41, "Mark", "Mark", "NT"],
    [42, "Luke", "Luke", "NT"],
    [43, "John", "John", "NT"],
    [44, "Acts", "Acts", "NT"],
    [45, "Romans", "Rom", "NT"],
    [46, "I Corinthians", "I Co", "NT"],
    [47, "II Corinthians", "II C", "NT"],
    [48, "Galatians", "Gal", "NT"],
    [49, "Ephesians", "Eph", "NT"],
    [50, "Philippians", "Phil", "NT"],
    [51, "Colossians", "Col", "NT"],
    [52, "I Thessalonians", "I Th", "NT"],
    [53, "II Thessalonians", "II T", "NT"],
    [54, "I Timothy", "I Ti", "NT"],
    [55, "II Timothy", "II T", "NT"],
    [56, "Titus", "Titus", "NT"],
    [57, "Philemon", "Phlm", "NT"],
    [58, "Hebrews", "Heb", "NT"],
    [59, "James", "Jas", "NT"],
    [60, "I Peter", "I Pe", "NT"],
    [61, "II Peter", "II P", "NT"],
    [62, "I John", "I Jo", "NT"],
    [63, "II John", "II J", "NT"],
    [64, "III John", "III ", "NT"],
    [65, "Jude", "Jude", "NT"],
    [66, "Revelation of John", "Reve", "NT"],
  ] as const

  const DEFAULT_BOOKS: Book[] = BIBLE_BOOKS.map(([num, name, abbr, test]) => ({
    id: num as number,
    translation_id: 1,
    book_number: num as number,
    name: name as string,
    abbreviation: abbr as string,
    testament: test as "OT" | "NT",
  }))

  mockIPC((cmd) => {
    switch (cmd) {
      case "list_translations":
        return DEFAULT_TRANSLATIONS
      case "list_books":
        return DEFAULT_BOOKS
      case "get_chapter":
      case "search_verses":
      case "semantic_search":
      case "get_cross_references":
      case "list_audio_devices":
      case "plugin:window|available_monitors":
      case "plugin:window|get_all_windows":
        return []
      case "check_ndi_availability":
        return {
          available: false,
          sdkVersion: null,
          libraryPath: null,
          error: "NDI requires the native Logos desktop app (`bun run tauri dev`), not the browser preview.",
        }
      case "get_ndi_status":
        return null
      case "start_ndi":
        throw new Error(
          "NDI requires the native Logos desktop app (`bun run tauri dev`), not the browser preview.",
        )
      case "stop_ndi":
      case "push_ndi_frame":
      case "push_ndi_frame_raw":
        return {}
      case "plugin:event|listen":
        return Math.floor(Math.random() * 100000) + 1
      case "plugin:event|emit":
      case "plugin:event|emit_to":
      case "plugin:event|unlisten":
      case "set_active_translation":
      case "stop_transcription":
      case "start_transcription":
      case "plugin:process|restart":
      case "plugin:process|exit":
        return {}
      default:
        return {}
    }
  })
}

export async function invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  if (typeof window !== "undefined" && window.__TAURI_INTERNALS__?.invoke) {
    return window.__TAURI_INTERNALS__.invoke(command, args)
  }
  return {} as T
}

// Stub classes that other plugins expect
export class Resource {
  rid: number
  constructor(rid: number) {
    this.rid = rid
  }
  async close() {}
}

export class Channel<T = unknown> {
  id: number = 0
  onmessage?: (message: T) => void
  constructor() {}
}

// Re-export anything else from core that callers might need
export const convertFileSrc = (filePath: string) => filePath
