import '@testing-library/jest-dom/vitest'
import { describe, it, expect, vi, beforeEach } from 'vitest'
import { render, screen, fireEvent } from '@testing-library/react'
import { PropertyFinancingCard } from './PropertyFinancingCard'
import type { Account, RealEstatePropertyLine } from '@/types/api'

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string) => key,
    i18n: { language: 'fr', resolvedLanguage: 'fr' },
  }),
}))

const navigate = vi.fn()
vi.mock('react-router', () => ({ useNavigate: () => navigate, useLocation: () => ({ pathname: '/accounts/1', search: '', hash: '', state: null, key: 'k' }) }))

const { accounts, mutate } = vi.hoisted(() => ({
  accounts: vi.fn(),
  mutate: vi.fn(),
}))

vi.mock('@/features/accounts/hooks', () => ({
  useAccounts: accounts,
  useUpdateDebtMetadata: () => ({
    mutate,
    isPending: false,
    isError: false,
    error: null,
  }),
}))

function loan(id: number, overrides: Partial<Account> = {}): Account {
  return {
    id,
    name: `Crédit ${id}`,
    type: 'LOAN',
    provider: 'Banque',
    currency: 'EUR',
    currentBalance: 168400,
    currentBalanceEur: 168400,
    lastSyncedAt: null,
    isManual: true,
    color: '#6366f1',
    ticker: null,
    logoUrl: null,
    logoKey: null,
    createdAt: '2026-01-01',
    hidden: false,
    listPosition: null,
    listCollapsed: false,
    isOwner: true,
    debt: {
      linkedAccountId: null,
      linkedAccountName: null,
      borrowedAmount: 200000,
      interestRate: 0.015,
      monthlyPayment: 820,
      lenderName: 'Banque',
      startDate: '2020-01-01',
      endDate: '2040-01-01',
      insuranceMonthly: 25.5,
      fileFees: 900,
    },
    ...overrides,
  }
}

function line(overrides: Partial<RealEstatePropertyLine> = {}): RealEstatePropertyLine {
  return {
    accountId: 8,
    name: 'Maison',
    color: '#6366f1',
    propertyType: 'HOUSE',
    category: null,
    city: 'Bordeaux',
    sharePercent: 100,
    grossValue: 412000,
    outstandingDebt: 168400,
    netValue: 243600,
    costBasis: 300000,
    unrealizedGain: 112000,
    surfaceArea: 100,
    rentalIncome: null,
    valuationMode: 'ESTIMATED',
    lastValuedAt: null,
    lastConfidence: null,
    loans: [{
      accountId: 9,
      name: 'Prêt immobilier',
      lenderName: 'Banque',
      outstandingBalance: 168400,
      sharePercent: 100,
      monthlyPayment: 820,
      endDate: '2040-01-01',
    }],
    ...overrides,
  }
}

describe('PropertyFinancingCard', () => {
  beforeEach(() => {
    navigate.mockReset()
    mutate.mockReset()
    accounts.mockReturnValue({ data: [] })
  })

  it('shows the gross value, the remaining debt and the net value', () => {
    accounts.mockReturnValue({ data: [loan(9, { name: 'Prêt immobilier', debt: { ...loan(9).debt!, linkedAccountId: 8 } })] })

    render(<PropertyFinancingCard line={line()} canEdit={false} />)

    expect(screen.getByText('property.financing.net')).toBeInTheDocument()
    // 412 000 − 168 400: the figure the owner came to read.
    expect(screen.getByText(/243[\s\u00a0\u202f]600/)).toBeInTheDocument()
    expect(screen.getByText('Prêt immobilier')).toBeInTheDocument()
  })

  it('attaches an unlinked loan by resending its whole debt, not just the link', () => {
    accounts.mockReturnValue({ data: [loan(11)] })

    render(<PropertyFinancingCard line={line({ loans: [], outstandingDebt: 0, netValue: 412000 })} canEdit />)

    fireEvent.click(screen.getByRole('button', { name: 'property.financing.attach' }))

    // PUT /accounts/{id}/debt upserts the row: sending only linkedAccountId would blank the rate,
    // the dates and the lender of an otherwise complete loan.
    expect(mutate).toHaveBeenCalledWith({
      id: 11,
      data: {
        linkedAccountId: 8,
        borrowedAmount: 200000,
        interestRate: 0.015,
        monthlyPayment: 820,
        lenderName: 'Banque',
        startDate: '2020-01-01',
        endDate: '2040-01-01',
        insuranceMonthly: 25.5,
        fileFees: 900,
      },
    })
  })

  it('detaches a linked loan without losing the rest of its debt', () => {
    accounts.mockReturnValue({ data: [loan(9, { debt: { ...loan(9).debt!, linkedAccountId: 8, linkedAccountName: 'Maison' } })] })

    render(<PropertyFinancingCard line={line()} canEdit />)

    fireEvent.click(screen.getByRole('button', { name: 'property.financing.detach' }))

    expect(mutate).toHaveBeenCalledWith(expect.objectContaining({
      id: 9,
      data: expect.objectContaining({ linkedAccountId: null, borrowedAmount: 200000 }),
    }))
  })

  it('keeps the association controls away from a co-owner', () => {
    accounts.mockReturnValue({ data: [loan(11)] })

    render(<PropertyFinancingCard line={line({ loans: [], outstandingDebt: 0, netValue: 412000 })} canEdit={false} />)

    expect(screen.queryByText('property.financing.attachable')).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'property.financing.attach' })).not.toBeInTheDocument()
  })
})
