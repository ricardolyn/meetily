'use client';

import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Button } from '@/components/ui/button';

interface ConfirmationModalProps {
  isOpen: boolean;
  /** Says exactly what will be deleted and whether it can be undone. */
  text: string;
  onConfirm: () => void;
  onCancel: () => void;
  title?: string;
  confirmLabel?: string;
}

/**
 * Confirmation for destructive actions. Built on the Radix dialog, so it
 * traps focus, closes on Escape and starts with focus on Cancel.
 */
export function ConfirmationModal({
  isOpen,
  text,
  onConfirm,
  onCancel,
  title = 'Confirm delete',
  confirmLabel = 'Delete',
}: ConfirmationModalProps) {
  return (
    <Dialog open={isOpen} onOpenChange={(open) => !open && onCancel()}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription className="text-gray-600">{text}</DialogDescription>
        </DialogHeader>
        <DialogFooter className="gap-2 sm:gap-0">
          <Button variant="outline" onClick={onCancel} autoFocus>
            Cancel
          </Button>
          <Button variant="red" onClick={onConfirm} className="bg-red-600 hover:bg-red-700">
            {confirmLabel}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
