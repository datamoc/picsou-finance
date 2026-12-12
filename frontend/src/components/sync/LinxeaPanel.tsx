import { PiggyBank } from '@phosphor-icons/react'
import { SidecarSessionPanel } from "@/components/sync/SidecarSessionPanel"

interface LinxeaPanelProps {
  onConnected?: () => void
}

/** Linxea's client space: e-mail + password, then a six-digit code e-mailed on every new browser. */
export function LinxeaPanel({ onConnected }: LinxeaPanelProps = {}) {
  return (
    <SidecarSessionPanel
      provider="linxea"
      translationPrefix="sync.linxea"
      fieldIdPrefix="linxea"
      loginIcon={PiggyBank}
      onConnected={onConnected}
    />
  )
}
