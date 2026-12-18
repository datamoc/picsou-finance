import { useState } from 'react'
import { ArrowsClockwise, Lock, ShieldCheck, User, Warning } from '@phosphor-icons/react'
import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import { Card, CardContent } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { useLucyaCompleteMfa, useLucyaRefresh } from '@/features/sync/hooks'
import { getErrorCode, getErrorStatus } from '@/lib/errors'

/** Backend error code -> `sync.lucya.errors.<suffix>`; any other failure reads as `serverError`. */
const ERROR_MESSAGE_SUFFIXES: Record<string, string> = {
  INVALID_CREDENTIALS: 'invalidCredentials',
  CAPTCHA_BLOCKED: 'captchaBlocked',
  MFA_TYPE_UNSUPPORTED: 'mfaTypeUnsupported',
  INVALID_OTP: 'invalidOtp',
  AUTH_ATTEMPT_EXPIRED: 'attemptExpired',
  RATE_LIMITED: 'tooManyAttempts',
  PORTFOLIO_INCOMPLETE: 'portfolioIncomplete',
  UPSTREAM_FORMAT_CHANGED: 'formatChanged',
  INVALID_DATA: 'invalidData',
}

function errorSuffix(error: unknown): string {
  if (getErrorStatus(error) === 429) return 'tooManyAttempts'
  return ERROR_MESSAGE_SUFFIXES[getErrorCode(error) ?? ''] ?? 'serverError'
}

interface LucyaPanelProps {
  /** Called once the contracts are written, so a host dialog can close. */
  onConnected?: () => void
}

/**
 * Lucya keeps nothing between two visits: signing in is how its contracts are refreshed, so there
 * is no session status, sync button or disconnection. An account that asks for the authenticator
 * code takes a second step: the sign-in waits in memory on the backend until the code is posted
 * or the attempt expires.
 */
export function LucyaPanel({ onConnected }: LucyaPanelProps = {}) {
  const { t } = useTranslation()
  const [identifier, setIdentifier] = useState('')
  const [password, setPassword] = useState('')
  const [processId, setProcessId] = useState<string | null>(null)
  const [code, setCode] = useState('')
  const refresh = useLucyaRefresh()
  const complete = useLucyaCompleteMfa()

  // The error of the step on screen; the code step owns the panel once it is open.
  const error = processId !== null ? complete.error : refresh.error
  const contractCount = refresh.data?.contractCount ?? complete.data?.contractCount
  const pending = refresh.isPending || complete.isPending

  const restart = () => {
    setProcessId(null)
    setCode('')
    complete.reset()
  }

  return (
    <div className="space-y-6">
      <Card size="sm">
        <CardContent>
          <p className="text-sm text-muted-foreground">{t('sync.lucya.scope')}</p>
          {contractCount !== undefined && (
            <p className="mt-2 text-sm text-emerald-600 dark:text-emerald-400" role="status">
              {t('sync.lucya.success', { count: contractCount })}
            </p>
          )}
        </CardContent>
      </Card>

      {error && (
        <Card size="sm" className="border-destructive/30">
          <CardContent className="flex items-center gap-3">
            <Warning className="size-5 shrink-0 text-destructive" />
            <p className="text-sm text-destructive" role="alert">
              {t(`sync.lucya.errors.${errorSuffix(error)}`)}
            </p>
          </CardContent>
        </Card>
      )}

      {processId === null ? (
        <form
          onSubmit={(event) => {
            event.preventDefault()
            refresh.mutate(
              { identifier: identifier.trim(), password },
              {
                onSuccess: (data) => {
                  if (data.mfaRequired && data.processId) {
                    setProcessId(data.processId)
                    setCode('')
                    return
                  }
                  onConnected?.()
                },
                // The password is dropped whatever the answer: the code step never sees it.
                onSettled: () => setPassword(''),
              },
            )
          }}
        >
          <Card size="sm">
            <CardContent className="space-y-4">
              <div className="space-y-2">
                <Label htmlFor="lucya-identifier">
                  <User className="mr-1 inline-block size-4" />
                  {t('sync.lucya.identifier')}
                </Label>
                <Input
                  id="lucya-identifier"
                  autoComplete="username"
                  value={identifier}
                  onChange={(event) => setIdentifier(event.target.value)}
                  required
                />
              </div>
              <div className="space-y-2">
                <Label htmlFor="lucya-password">
                  <Lock className="mr-1 inline-block size-4" />
                  {t('sync.lucya.password')}
                </Label>
                <Input
                  id="lucya-password"
                  type="password"
                  autoComplete="current-password"
                  value={password}
                  onChange={(event) => setPassword(event.target.value)}
                  required
                />
              </div>
              <Button type="submit" disabled={refresh.isPending}>
                <ArrowsClockwise className={refresh.isPending ? 'animate-spin' : undefined} />
                {t(refresh.isPending ? 'sync.lucya.refreshing' : 'sync.lucya.refresh')}
              </Button>
            </CardContent>
          </Card>
        </form>
      ) : (
        <form
          onSubmit={(event) => {
            event.preventDefault()
            complete.mutate(
              { processId, code: code.trim() },
              {
                onSuccess: () => {
                  // Back to the password step, but the mutation keeps its answer: the success
                  // line above still reads the count it brought back.
                  setProcessId(null)
                  setCode('')
                  onConnected?.()
                },
              },
            )
          }}
        >
          <Card size="sm">
            <CardContent className="space-y-4">
              <div className="space-y-2">
                <Label htmlFor="lucya-code">
                  <ShieldCheck className="mr-1 inline-block size-4" />
                  {t('sync.lucya.codeLabel')}
                </Label>
                <Input
                  id="lucya-code"
                  inputMode="numeric"
                  autoComplete="one-time-code"
                  pattern="[0-9]*"
                  maxLength={6}
                  placeholder="000000"
                  value={code}
                  onChange={(event) => setCode(event.target.value)}
                  required
                  autoFocus
                />
                <p className="text-sm text-muted-foreground">{t('sync.lucya.codeHint')}</p>
              </div>
              <div className="flex flex-wrap items-center gap-3">
                <Button type="submit" disabled={complete.isPending || code.trim().length !== 6}>
                  <ShieldCheck className={complete.isPending ? 'animate-spin' : undefined} />
                  {t(complete.isPending ? 'sync.lucya.verifying' : 'sync.lucya.verify')}
                </Button>
                <Button type="button" variant="ghost" onClick={restart} disabled={pending}>
                  {t('sync.lucya.restart')}
                </Button>
              </div>
            </CardContent>
          </Card>
        </form>
      )}
    </div>
  )
}
