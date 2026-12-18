import "@testing-library/jest-dom/vitest"
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { fireEvent, render, screen, waitFor } from "@testing-library/react"
import { beforeEach, describe, expect, it, vi } from "vitest"
import type { ReactNode } from "react"
import type { CreditAgricoleSessionStatus } from "@/types/api"

const { apiGet, apiPost, apiDelete } = vi.hoisted(() => ({
  apiGet: vi.fn(),
  apiPost: vi.fn(),
  apiDelete: vi.fn(),
}))

vi.mock("@/lib/api-client", () => ({
  api: { get: apiGet, post: apiPost, delete: apiDelete },
}))
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}))

const { CreditAgricoleTab } = await import("./CreditAgricoleTab")

const inactiveStatus: CreditAgricoleSessionStatus = {
  isActive: false,
  expiresAt: null,
  syncStatus: "IDLE",
  lastSyncStartedAt: null,
  lastSyncCompletedAt: null,
  lastSyncError: null,
}

function renderTab(onConnected?: () => void) {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  })
  function Wrapper({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={client}>{children}</QueryClientProvider>
  }
  render(<CreditAgricoleTab onConnected={onConnected} />, { wrapper: Wrapper })
}

describe("CreditAgricoleTab sign-in window", () => {
  beforeEach(() => {
    apiGet.mockReset()
    apiPost.mockReset()
    apiDelete.mockReset()
  })

  it("opens the Desktop window from the Crédit Agricole endpoint and offers no credential field", async () => {
    apiGet.mockResolvedValue({ data: { ...inactiveStatus, webviewLoginSupported: true } })
    apiPost.mockImplementation((url: string) =>
      url === "/credit-agricole/webview/start"
        ? Promise.resolve({ data: { processId: "ca-1", status: "WAITING_LOGIN" } })
        : Promise.reject(new Error(`Unexpected POST ${url}`)),
    )

    renderTab()
    const connect = await screen.findByRole("button", { name: "sync.creditAgricole.webview.connect" })
    expect(screen.queryByLabelText("sync.creditAgricole.password")).not.toBeInTheDocument()
    fireEvent.click(connect)

    await waitFor(() => expect(apiPost).toHaveBeenCalledWith("/credit-agricole/webview/start"))
    expect(await screen.findByText("sync.creditAgricole.webview.waiting")).toBeInTheDocument()
  })

  it("never posts a credential to the backend", async () => {
    apiGet.mockResolvedValue({ data: { ...inactiveStatus, webviewLoginSupported: true } })
    apiPost.mockResolvedValue({ data: { processId: "ca-2", status: "WAITING_LOGIN" } })

    renderTab()
    fireEvent.click(await screen.findByRole("button", { name: "sync.creditAgricole.webview.connect" }))
    await waitFor(() => expect(apiPost).toHaveBeenCalled())

    for (const [url] of apiPost.mock.calls) {
      expect(url).not.toContain("/auth/")
    }
  })
})
