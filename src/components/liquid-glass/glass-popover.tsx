'use client'

import {
  Popover,
  PopoverClose,
  PopoverContent,
  PopoverDescription,
  PopoverTitle,
  PopoverTrigger,
  type PopoverProps,
} from '@ui-sdk/react/popover'
import type { ComponentProps, ReactNode } from 'react'

export type GlassTempo = 'default' | 'quick'

export type GlassPopoverProps = PopoverProps & {
  from?: 'top' | 'bottom'
  tempo?: GlassTempo
}

export type GlassPopoverTriggerProps = {
  children?: ReactNode
  className?: string
} & Omit<ComponentProps<typeof PopoverTrigger>, 'children' | 'className' | 'render'>

export type GlassPopoverContentProps = {
  children?: ReactNode
  className?: string
  over?: 'center' | 'edge'
  side?: 'top' | 'bottom'
} & Omit<ComponentProps<typeof PopoverContent>, 'children' | 'className' | 'render' | 'side' | 'inline'>

export type GlassPopoverCloseProps = {
  variant?: 'quiet' | 'solid'
  className?: string
} & Omit<ComponentProps<typeof PopoverClose>, 'className' | 'render'>

export function GlassPopover({ children, from: _from, tempo: _tempo, ...options }: GlassPopoverProps) {
  return <Popover {...options}>{children}</Popover>
}

export function GlassPopoverTrigger({ children, className = '', ...rest }: GlassPopoverTriggerProps) {
  return (
    <PopoverTrigger
      data-glass-host=""
      className={`inline-flex h-12 shrink-0 cursor-pointer items-center justify-center gap-2 rounded-full border border-white/15 bg-white/10 px-5 text-[15px] font-medium whitespace-nowrap text-white outline-none select-none disabled:cursor-not-allowed disabled:opacity-40 [&_svg]:size-4 [&_svg]:shrink-0 ${className}`}
      {...rest}
    >
      {children}
    </PopoverTrigger>
  )
}

export function GlassPopoverContent({
  children,
  className = '',
  over = 'center',
  side = 'bottom',
  align = 'center',
  sideOffset,
  ...rest
}: GlassPopoverContentProps) {
  return (
    <PopoverContent
      data-glass-popup=""
      side={over === 'center' ? 'bottom' : side}
      align={align}
      sideOffset={sideOffset ?? 0}
      className={`lg-surface lg-popover outline-none ${className}`}
      {...rest}
    >
      <div data-glass-list="">{children}</div>
    </PopoverContent>
  )
}

export function GlassPopoverTitle({
  className = '',
  ...rest
}: { className?: string } & Omit<ComponentProps<typeof PopoverTitle>, 'className' | 'render'>) {
  return <PopoverTitle className={`text-[15px] font-semibold leading-tight ${className}`} {...rest} />
}

export function GlassPopoverDescription({
  className = '',
  ...rest
}: { className?: string } & Omit<ComponentProps<typeof PopoverDescription>, 'className' | 'render'>) {
  return <PopoverDescription className={`text-[13px] opacity-75 ${className}`} {...rest} />
}

export function GlassPopoverClose({ variant = 'quiet', className = '', ...rest }: GlassPopoverCloseProps) {
  const tone =
    variant === 'solid'
      ? 'bg-white/20 text-white hover:bg-white/30'
      : 'bg-white/10 text-white/90 hover:bg-white/20'
  return (
    <PopoverClose
      data-glass-host=""
      className={`inline-flex h-8 cursor-pointer items-center justify-center rounded-full px-3 text-[13px] font-medium outline-none transition-colors ${tone} ${className}`}
      {...rest}
    />
  )
}

export default GlassPopover
