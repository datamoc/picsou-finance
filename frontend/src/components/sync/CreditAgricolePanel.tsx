import { useMemo } from "react"
import { Bank } from '@phosphor-icons/react'
import { SidecarSessionPanel } from "@/components/sync/SidecarSessionPanel"
import { creditAgricoleApi } from "@/features/sync/api"

interface CreditAgricolePanelProps {
  onConnected?: () => void
}

/**
 * Crédit Agricole (Paris Île-de-France first): Picsou Desktop opens the bank's own sign-in page
 * in a window, so no identifier, keypad position or Sécuripass approval goes through Picsou.
 * There is no sign-in form: outside Picsou Desktop the connector is unavailable.
 */
export function CreditAgricolePanel({ onConnected }: CreditAgricolePanelProps = {}) {
  const webview = useMemo(
    () => ({
      start: () => creditAgricoleApi.startWebview(),
      getStatus: (processId: string) => creditAgricoleApi.getWebviewStatus(processId),
      cancel: (processId: string) => creditAgricoleApi.cancelWebview(processId),
    }),
    [],
  )
  return (
    <SidecarSessionPanel
      provider="creditAgricole"
      translationPrefix="sync.creditAgricole"
      fieldIdPrefix="credit-agricole"
      loginIcon={Bank}
      webview={webview}
      onConnected={onConnected}
    />
  )
}
