import type { DocPageContent } from '../docs-content'

const page = {
  order: 13.5,
  slug: 'scene3d-particles-tracking',
  title: '3D Compositor, Particles & Tracking',
  description:
    'Composite 2.5D/3D layers with cameras, lights, shadows, 3D extrusion, glTF models, GPU particles, 2D/3D camera tracking, and mesh warps.',
  category: 'Creative Tools',
  related: ['properties', 'effects-color', 'keyframes', 'shapes-masks'],
  sections: [
    {
      title: '2.5D/3D Layers, Cameras & Lights',
      blocks: [
        {
          kind: 'list',
          items: [
            'Open the **3D / VFX** inspector tab and enable **3D Layer** in the **Scene 3D** section to edit Z-position, X/Y/Z orientation, and 3D rotation with interactive viewport gizmos.',
            'Add **1-node** or **2-node Cameras** with Depth of Field bokeh, and switch the live viewport angle between Active Camera, Top, Left, and Custom View.',
            'Add **Directional, Point, Spot, or Ambient Lights** with 2×2 PCF soft shadows.',
            'Extrude text and vector shapes into watertight 3D geometry with bevels and PBR materials, or import `.glb`/`.gltf` 3D models lit by studio IBL.',
          ],
        },
      ],
    },
    {
      title: '3D GPU Particle System',
      blocks: [
        {
          kind: 'list',
          items: [
            'Attach a **GPU Particles** emitter from the **Particles** section inside **3D / VFX** (up to 50,000 simulated 3D particles on Metal and DX12).',
            'Tune emission rate, velocity, gravity, turbulence, lifetime, size, and color over life with deterministic frame-accurate seeking.',
          ],
        },
      ],
    },
    {
      title: '2D, Planar, Mask & 3D Camera Tracking',
      blocks: [
        {
          kind: 'list',
          items: [
            'Open the **Tracking & Warp** section inside the **3D / VFX** inspector tab to run **2D Point Tracking**, **4-Corner Planar Tracking**, or **Mask Tracking**, then bind solved motion to layers or Corner Pin.',
            'Run the built-in **3D Camera Tracker** (pure-Rust bundle-adjusted SfM) to solve camera motion directly into a native 3D camera and spawn ground-plane target layers.',
          ],
        },
      ],
    },
    {
      title: 'Puppet Pin & GPU Warps',
      blocks: [
        {
          kind: 'list',
          items: [
            'Place **Puppet Pins** directly on the preview canvas to animate organic ARAP mesh deformations over time.',
            'Combine with **Mesh Warp**, **Bezier Warp**, and **Liquify** GPU effects for localized distortion and retouching.',
          ],
        },
      ],
    },
  ],
} satisfies DocPageContent

export default page
