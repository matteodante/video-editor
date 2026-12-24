// What an agent can do with an engine command, a person can do in the interface through the same command.
// Every op and every field of the generated command types must be written somewhere in the UI source, or
// be explained below. This matches words only, so a common name such as `name` or `from` can pass without
// a real control: accepted, to keep the check simple.

import path from 'node:path'
import { SyntaxKind } from 'typescript/unstable/ast'

const CONTRACT_FILE = 'packages/host-bridge/src/session-commands.generated.ts'
const UI_SRC = 'packages/editor-ui/src/'

// `covered by ...`: the interface does the same through something else. `no control yet`: it does not.
const AGENT_ONLY = {
  addTrack: 'covered by setTracks (Add track in the timeline)',
  removeTrack: 'covered by setTracks (Delete track)',
  addLayer: 'covered by insertItems (media drops, the adjustment layer button, the Motion add-layer menu)',
  rippleDelete: 'covered by rippleDeleteItems (Ripple delete on the selection)',
  removePropertyLink: 'covered by setItemKeyframes (remove link on a Motion property row)',
  removePropertyExpression: 'covered by setItemKeyframes (remove expression in the dopesheet)',
  setMaskExpansion: 'covered by patchItems and setItemKeyframes (Mask Expansion slider)',
  setMaskBooleanMode: 'covered by patchItems `maskMode` (Mask Mode select)',
  createComposition: 'covered by upsertComposition (New composition dialog)',
  setMediaPath: "covered by media import and relink (the library's paths reach the engine as its media map)",
  removeMediaPath: 'covered by deleting media in the media library',
  addTextAnimator: 'covered by patchItems `textAnimators` (Text Animator panel)',
  removeTextAnimator: 'covered by patchItems `textAnimators` (Text Animator panel)',
  setTextAnimators: 'covered by patchItems `textAnimators` (Text Animator panel)',
  setTextPath: 'covered by patchItems `textPath` (path toggle in the Text Animator panel)',
  removeItem: 'covered by removeItems (Delete)',
  trimItem: 'covered by edgeTrim, rippleTrim, rollTrim, slipTrim and slideTrim (dragging a clip edge, the length field)',
  splitClip: 'covered by splitItems (Split at the playhead, the razor)',
  setTransform: 'covered by patchItems and setItemKeyframes (the Transform fields and the handles)',
  setCrop: 'covered by patchItems and setItemKeyframes (the Crop fields)',
  setBlendMode: 'covered by patchItems (Blend select)',
  removeKeyframe: 'covered by setItemKeyframes (Delete in the keyframe panel)',
  setPropertyLink: 'covered by setItemKeyframes (the link pick whip)',
  setPropertyExpression: 'covered by setItemKeyframes (the expression editor)',
  reorderEffects: 'covered by setItemEffects (dragging an effect in the list)',
  'updateTrack.sync_locked': 'covered by setTracks (Sync lock on the track header)',
  'setProjectMetadata.working_format': 'no control yet: working pictures of 16 or 32 bits',
  'recordAutomation.guard_frames': 'covered by the default guard of the recorded fader move',
  'normalizeStripLoudness.measured_true_peak_dbtp': 'no control yet: the loudness meter measures no true peak',
  'slideTrim.origin_ids': 'covered by the origin ids the engine keeps on its own',
  'applyPointTrack.timeline_frames': 'covered by the tracked curve, which is in the frames of the clip',
  'applyPlanarTrack.rect_origin': 'covered by the default: the box of the layer that is pinned',
  'applyPlanarTrack.rect_size': 'covered by the default: the box of the layer that is pinned',
  'applyPlanarTrack.timeline_frames': 'covered by the tracked curve, which is in the frames of the clip',
  'applyMaskTrack.timeline_frames': 'covered by the tracked curve, which is in the frames of the clip',
  'setLayer3d.collapse_transformations': 'covered by setTransform3d (Collapse Transformations)',
  'addCamera.point_of_interest': 'covered by steerCamera (the target fields of the new camera)',
  'applyCameraSolve.zoom_px': 'covered by its focal length and film size',
  'applyCameraSolve.timeline_frames': 'covered by the default: the solve is in frames of the timeline',
  'switchMulticamAngle.roll_cut_index': 'no control yet: a cut between angles is not rolled',
  'flattenMulticam.id_prefix': 'covered by the ids the engine makes on its own',
  addGltfModel: 'no control yet: media import takes no .glb or .gltf file',
  'CameraMove.rollDeg': 'no control yet',
  'MaskTrackSample.homography': 'covered by applyMaskTrack (the tracked curve goes back as the engine made it)',
  'PlanarTrackSample.homography': 'covered by applyPlanarTrack (the tracked curve goes back as the engine made it)',
  'PlanarTrackSample.inlierRatio': 'covered by applyPlanarTrack (the tracked curve goes back as the engine made it)',
  'PlanarTrackConfig.pyramidLevels': 'no control yet: the tracker panel sends no config',
  'PlanarTrackConfig.gridCols': 'no control yet: the tracker panel sends no config',
  'PlanarTrackConfig.gridRows': 'no control yet: the tracker panel sends no config',
  'PlanarTrackConfig.maxIcIterations': 'no control yet: the tracker panel sends no config',
  'PlanarTrackConfig.ransacIterations': 'no control yet: the tracker panel sends no config',
  'PlanarTrackConfig.ransacThresholdPx': 'no control yet: the tracker panel sends no config',
  'PlanarTrackConfig.minConfidence': 'no control yet: the tracker panel sends no config',
  'PointTrackConfig.pyramidLevels': 'no control yet: the tracker panel sends no config',
  'PointTrackConfig.maxIterations': 'no control yet: the tracker panel sends no config',
  'PointTrackConfig.minConfidence': 'no control yet: the tracker panel sends no config',
  'PointTrackConfig.forwardBackwardThreshold': 'no control yet: the tracker panel sends no config',
  'PointTrackConfig.updateTemplate': 'no control yet: the tracker panel sends no config',
  'PointTrackBindTarget.paramX': 'no control yet: a track binds to the transform or stabilizes, never to an effect point',
  'PointTrackBindTarget.paramY': 'no control yet: a track binds to the transform or stabilizes, never to an effect point',
  'PointTrackBindTarget.normalizeWidth': 'no control yet: a track binds to the transform or stabilizes, never to an effect point',
  'PointTrackBindTarget.normalizeHeight': 'no control yet: a track binds to the transform or stabilizes, never to an effect point',
}

// Only ever goes down.
const NO_CONTROL_CAP = 21

const walk = (node, visit) => {
  visit(node)
  node.forEachChild((child) => {
    walk(child, visit)
  })
}

/** The ops of `EditorCommand`, and `op.field` or `Type.field` for every field of the generated types. */
function readContract(sourceFile) {
  const ops = new Set()
  const fields = new Set()
  for (const statement of sourceFile.statements) {
    if (
      statement.kind !== SyntaxKind.InterfaceDeclaration &&
      statement.kind !== SyntaxKind.TypeAliasDeclaration
    ) {
      continue
    }
    const type = statement.name.text
    let op = ''
    walk(statement, (node) => {
      if (node.kind !== SyntaxKind.PropertySignature) return
      if (type !== 'EditorCommand') fields.add(`${type}.${node.name.text}`)
      else if (node.name.text === 'op') ops.add((op = node.type.literal.text))
      // Each variant starts with its op.
      else fields.add(`${op}.${node.name.text}`)
    })
  }
  return { ops, fields }
}

/** Collects the string literals, the property names a file writes, and the ops it sends (`op: '...'`). */
function readUiWords(sourceFile, { literals, written, sent }) {
  walk(sourceFile, (node) => {
    switch (node.kind) {
      case SyntaxKind.StringLiteral:
      case SyntaxKind.NoSubstitutionTemplateLiteral:
        literals.add(node.text)
        break
      case SyntaxKind.PropertyAssignment:
        if (node.name.text === 'op') {
          walk(node.initializer, (value) => {
            if (value.kind === SyntaxKind.StringLiteral) sent.add(value.text)
          })
        }
        written.add(node.name.text)
        break
      case SyntaxKind.ShorthandPropertyAssignment:
        written.add(node.name.text)
        break
      case SyntaxKind.BinaryExpression:
        if (
          node.operatorToken.kind === SyntaxKind.EqualsToken &&
          node.left.kind === SyntaxKind.PropertyAccessExpression
        ) {
          written.add(node.left.name.text)
        }
        break
    }
  })
}

export function agentParityProblems(contract, words, table = AGENT_ONLY, cap = NO_CONTROL_CAP) {
  const problems = []
  const used = new Map()
  for (const op of contract.ops) used.set(op, words.sent.has(op))
  for (const key of contract.fields) {
    const [owner, field] = key.split('.')
    // The entry of a command nobody sends speaks for its fields.
    if (used.get(owner) === false) continue
    used.set(key, words.literals.has(field) || words.written.has(field))
  }
  for (const [key, isUsed] of used) {
    if (!isUsed && !Object.hasOwn(table, key)) {
      problems.push(
        `agent-parity: ${key} is not in the interface: add a control under ${UI_SRC}, or explain it in AGENT_ONLY (scripts/agent-parity.mjs)`,
      )
    }
  }
  let open = 0
  for (const [key, reason] of Object.entries(table)) {
    if (!used.has(key)) {
      problems.push(`agent-parity: AGENT_ONLY has ${key}, which the engine no longer has: delete the entry`)
    } else if (used.get(key)) {
      problems.push(`agent-parity: AGENT_ONLY has ${key}, which the interface now writes: delete the entry`)
    }
    if (reason.startsWith('no control yet')) open++
    else if (!reason.startsWith('covered by ')) {
      problems.push(`agent-parity: AGENT_ONLY ${key}: the reason starts with "covered by " or "no control yet"`)
    }
  }
  if (open > cap) {
    problems.push(
      `agent-parity: ${open} entries say "no control yet", more than NO_CONTROL_CAP ${cap}: add the control instead`,
    )
  }
  return problems
}

/** Runs the check on the UI TypeScript program, which holds the generated types too. */
export function agentParityProblemsIn(program, root) {
  const words = { literals: new Set(), written: new Set(), sent: new Set() }
  let contract = null
  for (const file of program.getSourceFileNames()) {
    const rel = path.relative(root, file).split(path.sep).join('/')
    if (rel === CONTRACT_FILE) {
      contract = readContract(program.getSourceFile(file))
    } else if (
      rel.startsWith(UI_SRC) &&
      /\.tsx?$/.test(rel) &&
      !rel.startsWith(`${UI_SRC}studio/sdk/`) &&
      !/\.(test|spec|d|gen|generated)\.tsx?$|\/test-|test-helpers/.test(rel)
    ) {
      readUiWords(program.getSourceFile(file), words)
    }
  }
  if (!contract?.ops.size || !contract.fields.size) {
    return [`agent-parity: found no commands in ${CONTRACT_FILE}`]
  }
  return agentParityProblems(contract, words)
}
