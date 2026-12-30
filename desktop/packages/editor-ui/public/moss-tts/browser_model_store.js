(function initNanoReaderBrowserModelStore(globalScope) {
  const MANAGED_SCHEME = 'managed://';
  const DEFAULT_EXTERNAL_MODEL_KEY = 'browser-onnx-external';
  const INTERNAL_ROOT_DIR_NAME = 'nano-reader-browser-model-store';
  const HF_API_BASE = 'https://huggingface.co/api/models/';
  const HF_RESOLVE_BASE = 'https://huggingface.co/';
  const MODEL_REPOS = [
    {
      repoId: 'OpenMOSS-Team/MOSS-TTS-Nano-100M-ONNX',
      localDirName: 'MOSS-TTS-Nano-100M-ONNX',
      requiredFiles: [
        'browser_poc_manifest.json',
        'tts_browser_onnx_meta.json',
        'tokenizer.model',
        'moss_tts_prefill.onnx',
        'moss_tts_decode_step.onnx',
        'moss_tts_local_decoder.onnx',
        'moss_tts_local_cached_step.onnx',
        'moss_tts_local_fixed_sampled_frame.onnx',
        'moss_tts_global_shared.data',
        'moss_tts_local_shared.data'
      ]
    },
    {
      repoId: 'OpenMOSS-Team/MOSS-Audio-Tokenizer-Nano-ONNX',
      localDirName: 'MOSS-Audio-Tokenizer-Nano-ONNX',
      requiredFiles: [
        'codec_browser_onnx_meta.json',
        'moss_audio_tokenizer_encode.onnx',
        'moss_audio_tokenizer_encode.data',
        'moss_audio_tokenizer_decode_full.onnx',
        'moss_audio_tokenizer_decode_step.onnx',
        'moss_audio_tokenizer_decode_shared.data'
      ]
    }
  ];

  function normalizeRelativePath(relativePath) {
    const parts = String(relativePath || '')
      .replace(/\\/g, '/')
      .replace(/^\/+/, '')
      .replace(/\/+/g, '/')
      .split('/')
      .filter(Boolean);

    const resolvedParts = [];
    for (const part of parts) {
      if (part === '.') {
        continue;
      }
      if (part === '..') {
        if (resolvedParts.length > 0) {
          resolvedParts.pop();
        }
        continue;
      }
      resolvedParts.push(part);
    }
    return resolvedParts.join('/');
  }

  function normalizeManagedKey(key = DEFAULT_EXTERNAL_MODEL_KEY) {
    const normalized = String(key || DEFAULT_EXTERNAL_MODEL_KEY).trim();
    return normalized || DEFAULT_EXTERNAL_MODEL_KEY;
  }

  function getManagedDirectoryName(key = DEFAULT_EXTERNAL_MODEL_KEY) {
    return normalizeManagedKey(key)
      .replace(/[^A-Za-z0-9._-]/g, '_')
      .replace(/_+/g, '_');
  }

  function getManagedStorageLabel(key = DEFAULT_EXTERNAL_MODEL_KEY) {
    return `browser-managed:${normalizeManagedKey(key)}`;
  }

  function isManagedModelPath(pathValue) {
    return String(pathValue || '').trim().toLowerCase().startsWith(MANAGED_SCHEME);
  }

  function createManagedModelPath(key = DEFAULT_EXTERNAL_MODEL_KEY) {
    return `${MANAGED_SCHEME}${encodeURIComponent(normalizeManagedKey(key))}`;
  }

  function parseManagedModelKey(pathValue) {
    if (!isManagedModelPath(pathValue)) {
      return null;
    }
    return decodeURIComponent(String(pathValue).trim().slice(MANAGED_SCHEME.length));
  }

  async function getStorageRootDirectory() {
    const storage = globalScope.navigator?.storage;
    if (!storage || typeof storage.getDirectory !== 'function') {
      throw new Error('Browser-managed storage is not available in this browser context.');
    }

    try {
      if (typeof storage.persist === 'function') {
        await storage.persist();
      }
    } catch (error) {
      // Persist is best-effort only.
    }

    const originRoot = await storage.getDirectory();
    return originRoot.getDirectoryHandle(INTERNAL_ROOT_DIR_NAME, { create: true });
  }

  async function getDirectoryByRelativePath(rootHandle, relativePath, create = false) {
    const segments = normalizeRelativePath(relativePath).split('/').filter(Boolean);
    let current = rootHandle;
    for (const segment of segments) {
      current = await current.getDirectoryHandle(segment, { create });
    }
    return current;
  }

  async function getOptionalDirectoryHandleByRelativePath(rootHandle, relativePath) {
    try {
      return await getDirectoryByRelativePath(rootHandle, relativePath, false);
    } catch (error) {
      if (error && error.name === 'NotFoundError') {
        return null;
      }
      throw error;
    }
  }

  async function getManagedModelRootDirectory(key = DEFAULT_EXTERNAL_MODEL_KEY, create = false) {
    const rootHandle = await getStorageRootDirectory();
    const directoryName = getManagedDirectoryName(key);
    return create
      ? rootHandle.getDirectoryHandle(directoryName, { create: true })
      : getOptionalDirectoryHandleByRelativePath(rootHandle, directoryName);
  }

  async function getDirectoryRecord(key = DEFAULT_EXTERNAL_MODEL_KEY) {
    const normalizedKey = normalizeManagedKey(key);
    const handle = await getManagedModelRootDirectory(normalizedKey, false);
    if (!handle) {
      return null;
    }
    return {
      key: normalizedKey,
      label: getManagedStorageLabel(normalizedKey),
      updatedAt: null,
      handle
    };
  }

  async function getStoredDirectoryHandle(key = DEFAULT_EXTERNAL_MODEL_KEY) {
    return getManagedModelRootDirectory(normalizeManagedKey(key), false);
  }

  async function getDirectoryHandleByManagedPath(pathValue, create = false) {
    const key = parseManagedModelKey(pathValue);
    if (!key) {
      throw new Error(`Unsupported managed model path: ${pathValue}`);
    }
    const handle = await getManagedModelRootDirectory(key, create);
    if (!handle) {
      throw new Error('Browser-managed ONNX model storage is not initialized yet.');
    }
    return handle;
  }

  async function getFileHandleByRelativePath(rootHandle, relativePath, create = false) {
    const normalized = normalizeRelativePath(relativePath);
    if (!normalized) {
      throw new Error('Relative file path is empty.');
    }
    const segments = normalized.split('/').filter(Boolean);
    const fileName = segments.pop();
    const directoryHandle = segments.length > 0
      ? await getDirectoryByRelativePath(rootHandle, segments.join('/'), create)
      : rootHandle;
    return directoryHandle.getFileHandle(fileName, { create });
  }

  const COMPLETION_MARKER = 'verified-files-v1.json';

  async function verifyFile(rootHandle, relativePath, expected) {
    if (!Number.isSafeInteger(expected?.size) || expected.size < 1) {
      throw new Error(`Invalid model size for ${relativePath}`);
    }
    const handle = await getFileHandleByRelativePath(rootHandle, relativePath);
    const file = await handle.getFile();
    if (file.size !== expected.size) throw new Error(`Model size mismatch: ${relativePath}`);
    if (expected.sha256 != null) {
      const digest = await crypto.subtle.digest('SHA-256', await file.arrayBuffer());
      const hex = Array.from(new Uint8Array(digest), byte => byte.toString(16).padStart(2, '0')).join('');
      if (hex !== String(expected.sha256).toLowerCase()) {
        throw new Error(`Model checksum mismatch: ${relativePath}`);
      }
    }
  }

  async function removeFile(root, relativePath) {
    const parts = relativePath.split('/');
    const name = parts.pop();
    try {
      const parent = await getDirectoryByRelativePath(root, parts.join('/'));
      await parent.removeEntry(name);
    } catch (error) {
      if (error?.name !== 'NotFoundError') throw error;
    }
  }

  function throwIfAborted(signal) {
    if (signal && signal.aborted) {
      throw new DOMException('Model download cancelled.', 'AbortError');
    }
  }

  async function writeResponseToFile(rootHandle, relativePath, response, signal = undefined, limit = Infinity) {
    throwIfAborted(signal);
    const fileHandle = await getFileHandleByRelativePath(rootHandle, relativePath, true);
    const writable = await fileHandle.createWritable();
    let reader;
    let received = 0;
    try {
      await writable.truncate(0);
      if (response.body && typeof response.body.getReader === 'function') {
        reader = response.body.getReader();
        while (true) {
          throwIfAborted(signal);
          const { done, value } = await reader.read();
          if (done) {
            break;
          }
          if (value) {
            received += value.byteLength;
            if (received > limit) throw new Error(`Oversized model file: ${relativePath}`);
            await writable.write(value);
          }
        }
      } else {
        const buffer = await response.arrayBuffer();
        if (buffer.byteLength > limit) throw new Error(`Oversized model file: ${relativePath}`);
        await writable.write(buffer);
      }
      throwIfAborted(signal);
      await writable.close();
    } catch (error) {
      await reader?.cancel().catch(() => {});
      try {
        await writable.abort();
      } catch (abortError) {
        // Ignore abort cleanup failures.
      }
      throw error;
    }
  }

  async function readTextFromManagedPath(rootPath, relativePath) {
    const handle = await getDirectoryHandleByManagedPath(rootPath, false);
    const fileHandle = await getFileHandleByRelativePath(handle, relativePath, false);
    const file = await fileHandle.getFile();
    return file.text();
  }

  async function readBufferFromManagedPath(rootPath, relativePath) {
    const handle = await getDirectoryHandleByManagedPath(rootPath, false);
    const fileHandle = await getFileHandleByRelativePath(handle, relativePath, false);
    const file = await fileHandle.getFile();
    return new Uint8Array(await file.arrayBuffer());
  }

  async function fetchWithOptionalToken(url, accessToken = '', signal = undefined) {
    throwIfAborted(signal);
    const headers = {};
    const normalizedToken = String(accessToken || '').trim();
    if (normalizedToken) {
      headers.Authorization = `Bearer ${normalizedToken}`;
    }
    return fetch(url, {
      cache: 'no-store',
      headers,
      ...(signal ? { signal } : {})
    });
  }

  async function fetchRepoTree(repoId, accessToken = '', signal = undefined) {
    const url = `${HF_API_BASE}${repoId}/tree/main?recursive=1`;
    const response = await fetchWithOptionalToken(url, accessToken, signal);
    if (!response.ok) {
      throw new Error(`Failed to fetch Hugging Face repo tree for ${repoId} (status=${response.status}).`);
    }
    const data = await response.json();
    if (!Array.isArray(data)) {
      throw new Error(`Unexpected Hugging Face repo tree response for ${repoId}.`);
    }
    return data;
  }

  function buildRemotePathMap(treeRows, requiredFiles, repoId) {
    const fileMap = new Map();
    for (const row of treeRows) {
      const pathValue = String(row?.path || '');
      if (!pathValue || String(row?.type || '').toLowerCase() === 'directory') {
        continue;
      }
      const fileName = pathValue.split('/').pop();
      if (!requiredFiles.includes(fileName)) {
        continue;
      }
      const rawSize = row.size ?? row.lfs?.size;
      if (!Number.isSafeInteger(rawSize) || rawSize < 1) {
        throw new Error(`Invalid file size for ${fileName} in Hugging Face repo ${repoId}.`);
      }
      const current = fileMap.get(fileName);
      if (!current || pathValue.length < current.path.length) {
        fileMap.set(fileName, {
          path: pathValue,
          size: rawSize,
          sha256: row.sha256 ?? row.lfs?.oid ?? row.lfs?.sha256
        });
      }
    }
    for (const fileName of requiredFiles) {
      if (!fileMap.has(fileName)) {
        throw new Error(`Required file ${fileName} was not found in Hugging Face repo ${repoId}.`);
      }
    }
    return fileMap;
  }

  function buildResolveUrl(repoId, remotePath) {
    const encodedPath = normalizeRelativePath(remotePath).split('/').map(encodeURIComponent).join('/');
    return `${HF_RESOLVE_BASE}${repoId}/resolve/main/${encodedPath}?download=1`;
  }

  async function downloadRepoFiles(
    destinationHandle,
    repoSpec,
    onProgress = null,
    accessToken = '',
    signal = undefined,
    repoIndex = 0,
    repoCount = MODEL_REPOS.length,
    verified
  ) {
    throwIfAborted(signal);
    if (typeof onProgress === 'function') {
      onProgress({
        phase: 'tree',
        repoId: repoSpec.repoId,
        repoIndex,
        repoCount,
        message: `Scanning ${repoSpec.repoId}...`
      });
    }
    const treeRows = await fetchRepoTree(repoSpec.repoId, accessToken, signal);
    const remotePathMap = buildRemotePathMap(treeRows, repoSpec.requiredFiles, repoSpec.repoId);
    const totalFiles = repoSpec.requiredFiles.length;
    for (let index = 0; index < repoSpec.requiredFiles.length; index += 1) {
      throwIfAborted(signal);
      const fileName = repoSpec.requiredFiles[index];
      const expected = remotePathMap.get(fileName);
      const destinationPath = `${repoSpec.localDirName}/${fileName}`;
      if (typeof onProgress === 'function') {
        onProgress({
          phase: 'download',
          repoId: repoSpec.repoId,
          fileName,
          fileIndex: index + 1,
          fileCount: totalFiles,
          repoIndex,
          repoCount,
          destinationPath,
          message: `Downloading ${fileName} (${index + 1}/${totalFiles})...`
        });
      }
      const response = await fetchWithOptionalToken(
        buildResolveUrl(repoSpec.repoId, expected.path),
        accessToken,
        signal
      );
      if (!response.ok) {
        throw new Error(
          `Failed to download ${fileName} from ${repoSpec.repoId} (status=${response.status}).`
        );
      }
      try {
        await writeResponseToFile(destinationHandle, destinationPath, response, signal, expected.size);
        await verifyFile(destinationHandle, destinationPath, expected);
        throwIfAborted(signal);
        verified[destinationPath] = expected;
      } catch (error) {
        await removeFile(destinationHandle, destinationPath).catch(() => {});
        throw error;
      }
    }
  }

  async function hasCompleteExternalModelSet(rootHandle, signal) {
    try {
      const marker = await rootHandle.getFileHandle(COMPLETION_MARKER);
      const verified = JSON.parse(await (await marker.getFile()).text());
      for (const repoSpec of MODEL_REPOS) {
        for (const fileName of repoSpec.requiredFiles) {
          throwIfAborted(signal);
          const path = `${repoSpec.localDirName}/${fileName}`;
          await verifyFile(rootHandle, path, verified[path]);
        }
      }
      return true;
    } catch (error) {
      throwIfAborted(signal);
      return false;
    }
  }

  async function ensureExternalBrowserOnnxModels({
    key = DEFAULT_EXTERNAL_MODEL_KEY,
    onProgress = null,
    forceDownload = false,
    accessToken = '',
    signal = undefined
  } = {}) {
    throwIfAborted(signal);
    const normalizedKey = normalizeManagedKey(key);
    const rootHandle = await getManagedModelRootDirectory(normalizedKey, true);
    const alreadyComplete = !forceDownload && await hasCompleteExternalModelSet(rootHandle, signal);

    if (!alreadyComplete) {
      await removeFile(rootHandle, COMPLETION_MARKER);
      const verified = {};
      for (let repoIndex = 0; repoIndex < MODEL_REPOS.length; repoIndex += 1) {
        await downloadRepoFiles(
          rootHandle,
          MODEL_REPOS[repoIndex],
          onProgress,
          accessToken,
          signal,
          repoIndex,
          MODEL_REPOS.length,
          verified
        );
      }
      throwIfAborted(signal);
      try {
        await writeResponseToFile(rootHandle, COMPLETION_MARKER, new Response(JSON.stringify(verified)), signal);
      } catch (error) {
        await removeFile(rootHandle, COMPLETION_MARKER).catch(() => {});
        throw error;
      }
    } else if (typeof onProgress === 'function') {
      onProgress({
        phase: 'reuse',
        message: `Using existing browser-managed ONNX models for ${normalizedKey}.`
      });
    }

    return {
      key: normalizedKey,
      label: getManagedStorageLabel(normalizedKey),
      managedPath: createManagedModelPath(normalizedKey),
      downloaded: !alreadyComplete
    };
  }

  /**
   * Whether every required file of every repo of the model is already in OPFS.
   * The panel uses this to decide whether to show the first-use download size.
   */
  async function isExternalBrowserOnnxModelComplete(key = DEFAULT_EXTERNAL_MODEL_KEY) {
    const rootHandle = await getManagedModelRootDirectory(normalizeManagedKey(key), false);
    if (!rootHandle) {
      return false;
    }
    return hasCompleteExternalModelSet(rootHandle);
  }

  /**
   * Remove the model's OPFS folder when a cancelled download left it incomplete.
   * A complete model is kept.
   */
  async function removeIncompleteExternalBrowserOnnxModels(key = DEFAULT_EXTERNAL_MODEL_KEY) {
    const normalizedKey = normalizeManagedKey(key);
    const rootHandle = await getManagedModelRootDirectory(normalizedKey, false);
    if (!rootHandle) {
      return { removed: false, complete: false };
    }

    if (await hasCompleteExternalModelSet(rootHandle)) {
      return { removed: false, complete: true };
    }

    const storeRootHandle = await getStorageRootDirectory();
    await storeRootHandle.removeEntry(getManagedDirectoryName(normalizedKey), { recursive: true });
    return { removed: true, complete: false };
  }

  globalScope.NanoReaderBrowserModelStore = {
    MANAGED_SCHEME,
    DEFAULT_EXTERNAL_MODEL_KEY,
    MODEL_REPOS,
    isManagedModelPath,
    createManagedModelPath,
    parseManagedModelKey,
    getDirectoryRecord,
    getStoredDirectoryHandle,
    readTextFromManagedPath,
    readBufferFromManagedPath,
    ensureExternalBrowserOnnxModels,
    isExternalBrowserOnnxModelComplete,
    removeIncompleteExternalBrowserOnnxModels
  };
})(globalThis);
