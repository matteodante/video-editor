import { useMarkersStore } from '../stores/markers-store'
import { setInPoint, setOutPoint } from '../stores/timeline-actions'

export function useInOutPoints() {
  const inPoint = useMarkersStore((s) => s.inPoint)
  const outPoint = useMarkersStore((s) => s.outPoint)
  return { inPoint, outPoint, setInPoint, setOutPoint }
}
