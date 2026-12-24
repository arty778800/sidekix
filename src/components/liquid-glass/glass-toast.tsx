'use client'

import {
  Toast,
  ToastAction,
  ToastClose,
  ToastDescription,
  ToastRegion,
  ToastTitle,
  type ToastRegionProps,
} from '@ui-sdk/react/toast'
import type { ComponentProps, ReactNode } from 'react'

export { createToaster, toast } from '@ui-sdk/react/toast'
export type { Toast as GlassToastData } from '@ui-sdk/core/toast'

export type GlassToasterProps = Omit<ToastRegionProps, 'children'> & {
  gather?: boolean
  offset?: number
  className?: string
}

export function GlassToaster({
  gather: _gather,
  offset = 16,
  className = '',
  side = 'top',
  align = 'center',
  shortcut,
  ...rest
}: GlassToasterProps) {
  const edge =
    side === 'bottom'
      ? { bottom: offset }
      : { top: offset }
  const horiz =
    align === 'start'
      ? { left: offset }
      : align === 'end'
        ? { right: offset }
        : { left: '50%', transform: 'translateX(-50%)' }

  return (
    <ToastRegion
      data-slot="toast-region"
      side={side}
      align={align}
      shortcut={shortcut}
      style={{ position: 'fixed', zIndex: 9999, pointerEvents: 'none', ...edge, ...horiz }}
      className={`lg-toast-region flex flex-col items-center gap-2 ${className}`}
      {...rest}
    >
      {(t) => (
        <Toast
          key={t.id}
          data-glass-toast=""
          className="lg-surface lg-toast pointer-events-auto list-none rounded-full px-4 py-2 text-[13px] font-medium text-white shadow-lg outline-none"
        >
          <div className="flex items-center gap-2">
            <div className="flex-1 min-w-0">
              {t.title && <ToastTitle className="leading-snug">{t.title as ReactNode}</ToastTitle>}
              {t.description && (
                <ToastDescription className="text-[12px] opacity-75">{t.description as ReactNode}</ToastDescription>
              )}
            </div>
            {t.action && (
              <ToastAction className="rounded-full bg-white/15 px-2.5 py-0.5 text-[12px] hover:bg-white/25" />
            )}
          </div>
        </Toast>
      )}
    </ToastRegion>
  )
}

export function GlassToastTitle(props: ComponentProps<typeof ToastTitle>) {
  return <ToastTitle {...props} />
}

export function GlassToastDescription(props: ComponentProps<typeof ToastDescription>) {
  return <ToastDescription {...props} />
}

export function GlassToastAction(props: ComponentProps<typeof ToastAction>) {
  return <ToastAction {...props} />
}

export function GlassToastClose(props: ComponentProps<typeof ToastClose>) {
  return <ToastClose {...props} />
}

export default GlassToaster
