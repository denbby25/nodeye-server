const env = import.meta.env

export const monitoring = {
  name: env.VITE_MONITORING_NAME || 'Nodeye',
  logoLight: env.VITE_MONITORING_LOGO_LIGHT || '/brand/logo-light.png',
  logoDark: env.VITE_MONITORING_LOGO_DARK || '/brand/logo-dark.png',
  agentImage:
    env.VITE_MONITORING_AGENT_IMAGE || 'ghcr.io/denbby25/nodeye-agent:latest',
  currency: env.VITE_MONITORING_CURRENCY || 'USD',
  api: '/api/v1',
  liveUrl: '/api/v1/live',
  dockerDescription:
    env.VITE_MONITORING_DOCKER_DESCRIPTION ||
    'Monitor Docker resource usage and manage containers, images, volumes, and networks.',
  defaultChartRange: 'live' as const,
  basePath: '',
  hosted: false,
}

export function monitoringPath(path: string) {
  return monitoring.basePath + path
}
