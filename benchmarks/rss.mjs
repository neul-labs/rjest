import { readFileSync, readdirSync } from 'node:fs';

// Only inspect our preflight daemon and its direct children. Linux records
// children per thread, including workers started on a background thread.
export function daemonRssKiB(pid) {
  if (process.platform !== 'linux') return null;

  function rss(child, parent) {
    const status = readFileSync(`/proc/${child}/status`, 'utf8');
    if (Number(status.match(/^PPid:\s+(\d+)/m)?.[1]) !== parent) return null;
    return Number(status.match(/^VmRSS:\s+(\d+) kB/m)?.[1]) || null;
  }

  try {
    const daemon = rss(pid, process.pid);
    if (!daemon) return null;
    const tasks = `/proc/${pid}/task`;
    const children = new Set(readdirSync(tasks).flatMap(tid =>
      readFileSync(`${tasks}/${tid}/children`, 'utf8').match(/\d+/g) ?? []));
    const workers = [...children].map(child => rss(child, pid));
    if (!workers.length || workers.includes(null)) return null;
    return { daemon, total: workers.reduce((sum, amount) => sum + amount, daemon) };
  } catch {
    // Restricted procfs or a worker exited during sampling.
    return null;
  }
}
