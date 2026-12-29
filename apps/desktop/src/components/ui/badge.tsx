import type { ComponentProps } from 'react'
import { cn } from '../../lib/utils'

export function Badge({ className, variant = 'default', ...props }: ComponentProps<'span'> & { variant?: 'default' | 'success' | 'warning' | 'danger' }) {
  const variants = {
    default: 'border-slate-700 bg-slate-800 text-slate-200',
    success: 'border-emerald-500/30 bg-emerald-500/10 text-emerald-300',
    warning: 'border-amber-500/30 bg-amber-500/10 text-amber-300',
    danger: 'border-red-500/30 bg-red-500/10 text-red-300',
  }
  return <span className={cn('inline-flex rounded-full border px-2.5 py-0.5 text-xs font-medium', variants[variant], className)} {...props} />
}
