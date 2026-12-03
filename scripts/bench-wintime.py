#!/usr/bin/env python3
"""Windows stand-in for `/usr/bin/time -l`: run one command inside a job object and report what its
whole process tree used.

    python -I scripts/bench-wintime.py <result.json> -- <command> [args...]

The command starts suspended, joins a job object, then resumes, so every process it spawns is
counted. Wall time runs from resume until the command exits. CPU (user + kernel) and peak memory
come from the job's accounting once every process in it has exited; peak memory is the job's
`PeakJobMemoryUsed`, the most private memory the whole tree had committed at one time. The result
file gets one JSON object and the exit code is the command's. When `nvidia-smi` is on PATH, its
`dmon` samples NVIDIA utilisation once a second while the command runs (outside the job, so it is
not counted).
"""
import ctypes
import json
import shutil
import subprocess
import sys
import threading
import time
from ctypes import wintypes

CREATE_SUSPENDED = 0x4
PROCESS_TERMINATE = 0x1
PROCESS_SET_QUOTA = 0x100
STARTF_USESTDHANDLES = 0x100
HANDLE_FLAG_INHERIT = 0x1
JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE = 0x2000
JOB_BASIC_ACCOUNTING = 1
JOB_EXTENDED_LIMIT = 9
INFINITE = 0xFFFFFFFF
MB = 1024 * 1024
LINGER_GRACE_SEC = 10.0


class STARTUPINFOW(ctypes.Structure):
    _fields_ = [
        ('cb', wintypes.DWORD),
        ('lpReserved', wintypes.LPWSTR),
        ('lpDesktop', wintypes.LPWSTR),
        ('lpTitle', wintypes.LPWSTR),
        ('dwX', wintypes.DWORD),
        ('dwY', wintypes.DWORD),
        ('dwXSize', wintypes.DWORD),
        ('dwYSize', wintypes.DWORD),
        ('dwXCountChars', wintypes.DWORD),
        ('dwYCountChars', wintypes.DWORD),
        ('dwFillAttribute', wintypes.DWORD),
        ('dwFlags', wintypes.DWORD),
        ('wShowWindow', wintypes.WORD),
        ('cbReserved2', wintypes.WORD),
        ('lpReserved2', ctypes.c_void_p),
        ('hStdInput', wintypes.HANDLE),
        ('hStdOutput', wintypes.HANDLE),
        ('hStdError', wintypes.HANDLE),
    ]


class PROCESS_INFORMATION(ctypes.Structure):
    _fields_ = [
        ('hProcess', wintypes.HANDLE),
        ('hThread', wintypes.HANDLE),
        ('dwProcessId', wintypes.DWORD),
        ('dwThreadId', wintypes.DWORD),
    ]


class IO_COUNTERS(ctypes.Structure):
    _fields_ = [
        (name, ctypes.c_ulonglong)
        for name in ('Read', 'Write', 'Other', 'ReadBytes', 'WriteBytes', 'OtherBytes')
    ]


class JOBOBJECT_BASIC_LIMIT_INFORMATION(ctypes.Structure):
    _fields_ = [
        ('PerProcessUserTimeLimit', ctypes.c_int64),
        ('PerJobUserTimeLimit', ctypes.c_int64),
        ('LimitFlags', wintypes.DWORD),
        ('MinimumWorkingSetSize', ctypes.c_size_t),
        ('MaximumWorkingSetSize', ctypes.c_size_t),
        ('ActiveProcessLimit', wintypes.DWORD),
        ('Affinity', ctypes.c_size_t),
        ('PriorityClass', wintypes.DWORD),
        ('SchedulingClass', wintypes.DWORD),
    ]


class JOBOBJECT_EXTENDED_LIMIT_INFORMATION(ctypes.Structure):
    _fields_ = [
        ('BasicLimitInformation', JOBOBJECT_BASIC_LIMIT_INFORMATION),
        ('IoInfo', IO_COUNTERS),
        ('ProcessMemoryLimit', ctypes.c_size_t),
        ('JobMemoryLimit', ctypes.c_size_t),
        ('PeakProcessMemoryUsed', ctypes.c_size_t),
        ('PeakJobMemoryUsed', ctypes.c_size_t),
    ]


class JOBOBJECT_BASIC_ACCOUNTING_INFORMATION(ctypes.Structure):
    _fields_ = [
        ('TotalUserTime', ctypes.c_int64),
        ('TotalKernelTime', ctypes.c_int64),
        ('ThisPeriodTotalUserTime', ctypes.c_int64),
        ('ThisPeriodTotalKernelTime', ctypes.c_int64),
        ('TotalPageFaultCount', wintypes.DWORD),
        ('TotalProcesses', wintypes.DWORD),
        ('ActiveProcesses', wintypes.DWORD),
        ('TotalTerminatedProcesses', wintypes.DWORD),
    ]


class PROCESS_MEMORY_COUNTERS(ctypes.Structure):
    _fields_ = [
        ('cb', wintypes.DWORD),
        ('PageFaultCount', wintypes.DWORD),
        ('PeakWorkingSetSize', ctypes.c_size_t),
        ('WorkingSetSize', ctypes.c_size_t),
        ('QuotaPeakPagedPoolUsage', ctypes.c_size_t),
        ('QuotaPagedPoolUsage', ctypes.c_size_t),
        ('QuotaPeakNonPagedPoolUsage', ctypes.c_size_t),
        ('QuotaNonPagedPoolUsage', ctypes.c_size_t),
        ('PagefileUsage', ctypes.c_size_t),
        ('PeakPagefileUsage', ctypes.c_size_t),
    ]


k32 = ctypes.WinDLL('kernel32', use_last_error=True)
k32.CreateJobObjectW.restype = wintypes.HANDLE
k32.CreateJobObjectW.argtypes = [ctypes.c_void_p, wintypes.LPCWSTR]
k32.SetInformationJobObject.argtypes = [wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p, wintypes.DWORD]
k32.QueryInformationJobObject.argtypes = [
    wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p, wintypes.DWORD, ctypes.c_void_p,
]
k32.CreateProcessW.argtypes = [
    wintypes.LPCWSTR, wintypes.LPWSTR, ctypes.c_void_p, ctypes.c_void_p, wintypes.BOOL,
    wintypes.DWORD, ctypes.c_void_p, wintypes.LPCWSTR, ctypes.c_void_p, ctypes.c_void_p,
]
k32.AssignProcessToJobObject.argtypes = [wintypes.HANDLE, wintypes.HANDLE]
k32.OpenProcess.restype = wintypes.HANDLE
k32.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
k32.ResumeThread.argtypes = [wintypes.HANDLE]
k32.WaitForSingleObject.argtypes = [wintypes.HANDLE, wintypes.DWORD]
k32.WaitForSingleObject.restype = wintypes.DWORD
k32.GetExitCodeProcess.argtypes = [wintypes.HANDLE, ctypes.POINTER(wintypes.DWORD)]
k32.TerminateJobObject.argtypes = [wintypes.HANDLE, wintypes.UINT]
k32.TerminateProcess.argtypes = [wintypes.HANDLE, wintypes.UINT]
k32.CloseHandle.argtypes = [wintypes.HANDLE]
k32.GetStdHandle.restype = wintypes.HANDLE
k32.GetStdHandle.argtypes = [wintypes.DWORD]
k32.SetHandleInformation.argtypes = [wintypes.HANDLE, wintypes.DWORD, wintypes.DWORD]
k32.K32GetProcessMemoryInfo.argtypes = [wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD]


def check(ok, what):
    if not ok:
        raise ctypes.WinError(ctypes.get_last_error(), what)


def kill_on_close_job():
    """A job whose processes die when this helper's handle closes, even if the helper is killed."""
    job = k32.CreateJobObjectW(None, None)
    check(job, 'CreateJobObjectW')
    limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION()
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
    check(k32.SetInformationJobObject(job, JOB_EXTENDED_LIMIT, ctypes.byref(limits), ctypes.sizeof(limits)), 'SetInformationJobObject')
    return job


def query_job(job, info_class, struct):
    info = struct()
    check(k32.QueryInformationJobObject(job, info_class, ctypes.byref(info), ctypes.sizeof(info), None), 'QueryInformationJobObject')
    return info


class GpuSampler:
    """Collects `nvidia-smi dmon -s u` rows (sm/mem/enc/dec % per second) in a background thread."""

    def __init__(self):
        smi = shutil.which('nvidia-smi')
        self.rows = []
        self.proc = None
        if not smi:
            return
        self.proc = subprocess.Popen(
            [smi, 'dmon', '-s', 'u', '-d', '1'],
            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True,
        )
        # Its own job, not the measured one: it is not counted, and it cannot outlive a killed helper.
        self.job = kill_on_close_job()
        handle = k32.OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, False, self.proc.pid)
        if handle:
            k32.AssignProcessToJobObject(self.job, handle)
            k32.CloseHandle(handle)
        self.first_row = threading.Event()
        threading.Thread(target=self._read, daemon=True).start()
        self.first_row.wait(5.0)

    def _read(self):
        names = None
        for line in self.proc.stdout:
            parts = line.split()
            if not parts:
                continue
            if parts[0] == '#':
                names = names or parts[1:]
                continue
            if names and len(parts) == len(names):
                row = {n: (int(v) if v.isdigit() else None) for n, v in zip(names, parts)}
                self.rows.append((time.perf_counter(), row))
                self.first_row.set()

    def summary(self, t_start, t_end):
        if not self.proc:
            return None
        self.proc.terminate()
        rows = [r for t, r in self.rows if t_start <= t <= t_end + 1.0]

        def stat(key):
            vals = [r[key] for r in rows if r.get(key) is not None]
            if not vals:
                return None
            return {'max': max(vals), 'mean': round(sum(vals) / len(vals), 1)}

        return {'samples': len(rows), 'smPct': stat('sm'), 'encPct': stat('enc'), 'decPct': stat('dec')}


def main():
    argv = sys.argv[1:]
    if len(argv) < 3 or argv[1] != '--':
        sys.exit('usage: bench-wintime.py <result.json> -- <command> [args...]')
    result_path, cmd = argv[0], argv[2:]
    exe = shutil.which(cmd[0]) or cmd[0]
    cmdline = ctypes.create_unicode_buffer(subprocess.list2cmdline([exe, *cmd[1:]]))

    job = kill_on_close_job()

    std =[k32.GetStdHandle(n & 0xFFFFFFFF) for n in (-10, -11, -12)]
    for h in std:
        if h:
            k32.SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT)
    si = STARTUPINFOW(cb=ctypes.sizeof(STARTUPINFOW), dwFlags=STARTF_USESTDHANDLES)
    si.hStdInput, si.hStdOutput, si.hStdError = std
    pi = PROCESS_INFORMATION()
    check(
        k32.CreateProcessW(exe, cmdline, None, None, True, CREATE_SUSPENDED, None, None, ctypes.byref(si), ctypes.byref(pi)),
        f'CreateProcessW({exe})',
    )
    if not k32.AssignProcessToJobObject(job, pi.hProcess):
        err = ctypes.get_last_error()
        k32.TerminateProcess(pi.hProcess, 1)
        raise ctypes.WinError(err, 'AssignProcessToJobObject')

    gpu = GpuSampler()
    t_start = time.perf_counter()
    check(k32.ResumeThread(pi.hThread) != 0xFFFFFFFF, 'ResumeThread')
    k32.WaitForSingleObject(pi.hProcess, INFINITE)
    t_end = time.perf_counter()

    deadline = t_end + LINGER_GRACE_SEC
    lingering = query_job(job, JOB_BASIC_ACCOUNTING, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).ActiveProcesses
    while lingering and time.perf_counter() < deadline:
        time.sleep(0.05)
        lingering = query_job(job, JOB_BASIC_ACCOUNTING, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).ActiveProcesses
    if lingering:
        k32.TerminateJobObject(job, 1)
        k32.WaitForSingleObject(pi.hProcess, INFINITE)

    acct = query_job(job, JOB_BASIC_ACCOUNTING, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION)
    ext = query_job(job, JOB_EXTENDED_LIMIT, JOBOBJECT_EXTENDED_LIMIT_INFORMATION)
    mem = PROCESS_MEMORY_COUNTERS(cb=ctypes.sizeof(PROCESS_MEMORY_COUNTERS))
    root_ws = mem.PeakWorkingSetSize / MB if k32.K32GetProcessMemoryInfo(pi.hProcess, ctypes.byref(mem), mem.cb) else None
    code = wintypes.DWORD()
    k32.GetExitCodeProcess(pi.hProcess, ctypes.byref(code))

    result = {
        'wallSec': round(t_end - t_start, 4),
        'userCpuSec': round(acct.TotalUserTime / 1e7, 3),
        'sysCpuSec': round(acct.TotalKernelTime / 1e7, 3),
        'peakJobCommitMb': round(ext.PeakJobMemoryUsed / MB, 1),
        'peakProcessCommitMb': round(ext.PeakProcessMemoryUsed / MB, 1),
        'rootPeakWorkingSetMb': round(root_ws, 1) if root_ws is not None else None,
        'processes': acct.TotalProcesses,
        'lingeringProcesses': lingering,
        'exitCode': code.value,
        'gpu': gpu.summary(t_start, t_end),
    }
    with open(result_path, 'w', encoding='utf-8') as f:
        json.dump(result, f)
    for h in (pi.hThread, pi.hProcess, job):
        k32.CloseHandle(h)
    sys.exit(code.value)


if __name__ == '__main__':
    main()
