import { Dashboard } from "@/components/layout/dashboard"
import { useRemoteControl } from "@/hooks/use-remote-control"
import { useNdiOutput } from "@/hooks/use-ndi-output"
import { TutorialOverlay } from "@/components/tutorial/tutorial-overlay"
import { Toaster } from "sonner"

function NdiOutputBridge() {
  useNdiOutput()
  return null
}

export function App() {
  useRemoteControl()
  return (
    <>
      <NdiOutputBridge />
      <Dashboard />
      <TutorialOverlay />
      <Toaster position="bottom-right" />
    </>
  )
}

export default App
