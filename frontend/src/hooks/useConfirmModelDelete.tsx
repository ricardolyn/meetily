'use client';

import { useState } from 'react';
import { ConfirmationModal } from '@/components/ConfirmationModel/confirmation-modal';

/**
 * Ask before deleting a downloaded model: models are large and have to be
 * downloaded again. `requestDelete(name)` opens the dialog; render `dialog`.
 */
export function useConfirmModelDelete(
  deleteModel: (name: string) => void,
  describe: (name: string) => string,
) {
  const [pending, setPending] = useState<string | null>(null);

  const dialog = (
    <ConfirmationModal
      isOpen={pending !== null}
      title="Delete model?"
      text={
        pending
          ? `${describe(pending)} will be removed from this Mac. You'll need to download it again to use it.`
          : ''
      }
      onCancel={() => setPending(null)}
      onConfirm={() => {
        const name = pending;
        setPending(null);
        if (name) deleteModel(name);
      }}
    />
  );

  return { requestDelete: setPending, dialog };
}
