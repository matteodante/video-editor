import { createRouter } from '@tanstack/react-router'
import { RouteErrorScreen } from './route-error'
import { routeTree } from '../routeTree.gen'

export const router = createRouter({
  routeTree,
  basepath: '/',
  defaultErrorComponent: RouteErrorScreen,
})

declare module '@tanstack/react-router' {
  interface Register {
    router: typeof router
  }
}
