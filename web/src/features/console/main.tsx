import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { DirectionProvider } from '@/context/direction-provider'
import { ThemeProvider } from '@/context/theme-provider'
import { Toaster } from '@/components/ui/sonner'
import { TooltipProvider } from '@/components/ui/tooltip'
import { MonitoringApp } from './monitoring-app'
import './monitoring.css'

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <ThemeProvider>
      <DirectionProvider>
        <TooltipProvider delayDuration={200}>
          <MonitoringApp />
          <Toaster />
        </TooltipProvider>
      </DirectionProvider>
    </ThemeProvider>
  </StrictMode>
)
