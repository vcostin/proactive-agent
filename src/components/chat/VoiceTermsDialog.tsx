/**
 * Asked once, before the first natural voice is downloaded. The license of the
 * speech model (BigScience Open RAIL-M) requires that its users are told of the
 * restrictions on use and are bound by them.
 */
import { useState } from 'react';
import { api } from '../../ipc.ts';
import { ConfirmDialog } from '../common/Dialog.tsx';

export function VoiceTermsDialog({ size, onAgree, onCancel }: {
  size: string;
  onAgree: () => void;
  onCancel: () => void;
}) {
  const [license, setLicense] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const showLicense = () => {
    api.getVoiceLicense().then(setLicense, e => setError(String(e)));
  };

  return (
    <ConfirmDialog
      title="Terms of the natural voices"
      confirm={`Agree and download ${size}`}
      error={error}
      onConfirm={onAgree}
      onCancel={onCancel}
    >
      <p>
        These voices use Supertonic 3, a speech model by Supertone Inc. It is free to use, but its
        license (BigScience Open RAIL-M) does not allow everything. By downloading it you agree
        not to use it, or what it says:
      </p>
      <ul>
        <li>to break the law, or to exploit or harm minors or other vulnerable people</li>
        <li>to harass, defame, discriminate against or harm anyone, or to spread false information or personal data that harms them</li>
        <li>to impersonate someone without their consent</li>
        <li>in anything you share, without saying clearly that it was made by a machine</li>
        <li>for medical advice or for interpreting medical results</li>
        <li>for law enforcement, justice, immigration or asylum decisions, or for automated decisions about someone’s legal rights</li>
      </ul>
      <p className="muted small">
        This is a summary. The license itself applies. The voices work on this computer, and nothing
        you write or hear is sent anywhere.
      </p>
      {license
        ? <pre className="license" tabIndex={0} aria-label="License">{license}</pre>
        : <button type="button" onClick={showLicense}>Read the license</button>}
    </ConfirmDialog>
  );
}
