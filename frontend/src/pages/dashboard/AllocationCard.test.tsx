import { render } from '@testing-library/react'
import { MemoryRouter } from 'react-router'
import { describe, expect, it, vi } from 'vitest'
import { AllocationCard } from './AllocationCard'

vi.mock('react-i18next', () => ({ useTranslation: () => ({ t: (key: string) => key }) }))
vi.mock('@/hooks/use-money', () => ({ useMoney: () => ({ amount: (value: number) => String(value) }) }))

describe('AllocationCard', () => {
  it('marks each bar with its rank, which the rainbow palette colours', () => {
    const items = [
      { accountType: 'CHECKING', balanceEur: 300 },
      { accountType: 'SAVINGS', balanceEur: 100 },
    ] as never
    const { container } = render(<MemoryRouter><AllocationCard items={items} /></MemoryRouter>)

    const fills = [...container.querySelectorAll<HTMLElement>('li [aria-hidden] > div')]
    expect(fills.map((fill) => fill.dataset.rank)).toEqual(['1', '2'])
  })
})
