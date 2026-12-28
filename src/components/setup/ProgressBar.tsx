import { DownloadProgress } from '../../types';
import { formatBytes } from './format';

export function ProgressBar({ progress }: { progress?: DownloadProgress }) {
  const done = progress?.downloaded ?? 0;
  const total = progress?.total ?? 0;
  const percent = total > 0 ? Math.floor((done / total) * 100) : 0;
  return (
    <div className="setup-progress">
      <progress max={100} value={percent} />
      <span>
        {total === 0
          ? 'Starting…'
          : done >= total
            ? 'Checking and installing…'
            : `${formatBytes(done)} of ${formatBytes(total)} (${percent}%)`}
      </span>
    </div>
  );
}
