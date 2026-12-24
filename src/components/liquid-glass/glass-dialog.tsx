'use client'

import {
  Dialog,
  DialogBackdrop,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogTitle,
  DialogTrigger,
  type DialogProps,
} from '@ui-sdk/react/dialog'
import type { ComponentProps, ReactNode } from 'react'

export { createDialogController } from '@ui-sdk/react/dialog'

export type GlassDialogProps = DialogProps

export type GlassDialogContentProps = {
  children?: ReactNode
  className?: string
} & Omit<ComponentProps<typeof DialogContent>, 'children' | 'className' | 'render'>

export function GlassDialog({ children, ...rest }: GlassDialogProps) {
  return <Dialog {...rest}>{children}</Dialog>
}

export function GlassDialogTrigger({
  className = '',
  ...rest
}: { className?: string } & Omit<ComponentProps<typeof DialogTrigger>, 'className' | 'render'>) {
  return <DialogTrigger data-glass-host="" className={className} {...rest} />
}

export function GlassDialogContent({ children, className = '', ...rest }: GlassDialogContentProps) {
  return (
    <>
      <DialogBackdrop className="lg-dialog-backdrop" />
      <DialogContent
        data-glass-popup=""
        className={`lg-surface lg-dialog outline-none ${className}`}
        {...rest}
      >
        {children}
      </DialogContent>
    </>
  )
}

export function GlassDialogTitle({
  className = '',
  ...rest
}: { className?: string } & Omit<ComponentProps<typeof DialogTitle>, 'className' | 'render'>) {
  return <DialogTitle className={`text-[17px] font-semibold leading-tight ${className}`} {...rest} />
}

export function GlassDialogDescription({
  className = '',
  ...rest
}: { className?: string } & Omit<ComponentProps<typeof DialogDescription>, 'className' | 'render'>) {
  return <DialogDescription className={`mt-1 text-[13px] opacity-75 ${className}`} {...rest} />
}

export function GlassDialogClose({
  className = '',
  ...rest
}: { className?: string } & Omit<ComponentProps<typeof DialogClose>, 'className' | 'render'>) {
  return (
    <DialogClose
      data-glass-host=""
      className={`inline-flex h-9 cursor-pointer items-center justify-center rounded-full bg-white/10 px-4 text-[13px] font-medium text-white outline-none hover:bg-white/20 ${className}`}
      {...rest}
    />
  )
}

export default GlassDialog
