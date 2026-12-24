'use client'

import { Menu, MenuContent, MenuItem, MenuSeparator, MenuTrigger, type MenuProps } from '@ui-sdk/react/menu'
import type { ComponentProps, CSSProperties, ReactNode } from 'react'

export type GlassDropdownMenuProps = MenuProps & {
  tempo?: 'default' | 'quick'
  over?: 'center' | 'edge'
}

export type GlassDropdownMenuTriggerProps = {
  children?: ReactNode
  className?: string
} & Omit<ComponentProps<typeof MenuTrigger>, 'children' | 'className' | 'render'>

export type GlassDropdownMenuContentProps = {
  children?: ReactNode
  className?: string
} & Omit<ComponentProps<typeof MenuContent>, 'children' | 'className' | 'render'>

export type GlassDropdownMenuItemProps = {
  className?: string
} & Omit<ComponentProps<typeof MenuItem>, 'className' | 'render'>

export function GlassDropdownMenu({ children, tempo: _tempo, over: _over, ...rest }: GlassDropdownMenuProps) {
  return <Menu {...rest}>{children}</Menu>
}

export function GlassDropdownMenuTrigger({ children, className = '', ...rest }: GlassDropdownMenuTriggerProps) {
  return (
    <MenuTrigger
      data-glass-host=""
      className={`inline-flex h-10 shrink-0 cursor-pointer items-center justify-center gap-2 rounded-full border border-white/15 bg-white/10 px-4 text-[14px] font-medium whitespace-nowrap text-white outline-none select-none [&_svg]:size-4 [&_svg]:shrink-0 ${className}`}
      {...rest}
    >
      {children}
    </MenuTrigger>
  )
}

export function GlassDropdownMenuContent({
  children,
  className = '',
  sideOffset = 8,
  align = 'center',
  ...rest
}: GlassDropdownMenuContentProps) {
  return (
    <MenuContent
      data-glass-popup=""
      sideOffset={sideOffset}
      align={align}
      className={`lg-surface lg-menu min-w-44 rounded-3xl p-1.5 text-[15px] text-white outline-none ${className}`}
      {...rest}
    >
      <div data-glass-list="" className="flex flex-col">
        {children}
      </div>
    </MenuContent>
  )
}

export function GlassDropdownMenuItem({ className = '', ...rest }: GlassDropdownMenuItemProps) {
  return (
    <MenuItem
      className={`relative flex h-10 cursor-pointer items-center gap-2.5 rounded-2xl px-3.5 font-medium whitespace-nowrap outline-none select-none data-[disabled]:cursor-not-allowed data-[highlighted]:bg-white/15 data-[destructive]:text-red-400 [&_svg]:size-4 [&_svg]:shrink-0 ${className}`}
      {...rest}
    />
  )
}

export function GlassDropdownMenuSeparator({ className = '', style }: { className?: string; style?: CSSProperties }) {
  return <MenuSeparator style={style} className={`mx-3.5 my-1 h-px shrink-0 bg-white/15 ${className}`} />
}

export default GlassDropdownMenu
