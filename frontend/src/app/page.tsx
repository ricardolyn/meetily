'use client';

import { useState, useEffect, useRef } from 'react';
import { motion } from 'framer-motion';
import { RecordingControls } from '@/components/RecordingControls';
import { useSidebar } from '@/components/Sidebar/SidebarProvider';
import { usePermissionCheck } from '@/hooks/usePermissionCheck';
import { useRecordingState, RecordingStatus } from '@/contexts/RecordingStateContext';
import { useTranscripts } from '@/contexts/TranscriptContext';
import { useConfig } from '@/contexts/ConfigContext';
import { StatusOverlays } from '@/app/_components/StatusOverlays';
import Analytics from '@/lib/analytics';
import { SettingsModals } from './_components/SettingsModal';
import { TranscriptPanel } from './_components/TranscriptPanel';
import { useModalState } from '@/hooks/useModalState';
import { useRecordingStateSync } from '@/hooks/useRecordingStateSync';
import { useRecordingStart } from '@/hooks/useRecordingStart';
import { useRecordingStop } from '@/hooks/useRecordingStop';
import { ProjectPicker } from '@/components/RecordingControls/ProjectPicker';
import { LiveNotesPill } from '@/components/RecordingControls/LiveNotesPill';
import { SidePanel } from '@/components/SidePanel/SidePanel';
import { useLiveNotes } from '@/hooks/useLiveNotes';
import { useLiveNotesContext } from '@/contexts/LiveNotesContext';
import { ChatPill } from '@/components/RecordingControls/ChatPill';
import { ChatPanel } from '@/components/Chat/ChatPanel';
import { useLiveChat } from '@/hooks/useLiveChat';
import { useChatContext } from '@/contexts/ChatContext';
import { CoachPill } from '@/components/RecordingControls/CoachPill';
import { InterruptGuardPill } from '@/components/RecordingControls/InterruptGuardPill';
import { CoachContextButton } from '@/components/RecordingControls/CoachContextButton';
import { useCoach } from '@/hooks/useCoach';
import { useCoachContext } from '@/contexts/CoachContext';
import { useSidePanelWindow } from '@/hooks/useSidePanelWindow';
import { useHorizontalResize } from '@/hooks/useHorizontalResize';
import { useTranscriptRecovery } from '@/hooks/useTranscriptRecovery';
import { TranscriptRecovery } from '@/components/TranscriptRecovery';
import { indexedDBService } from '@/services/indexedDBService';
import { toast } from 'sonner';
import { useRouter } from 'next/navigation';

export default function Home() {
  // Local page state (not moved to contexts)
  const [isRecording, setIsRecordingState] = useState(false);
  const [barHeights, setBarHeights] = useState(['58%', '76%', '58%']);
  const [showRecoveryDialog, setShowRecoveryDialog] = useState(false);

  // Use contexts for state management
  const { meetingTitle } = useTranscripts();
  const { transcriptModelConfig, selectedDevices } = useConfig();
  const recordingState = useRecordingState();

  // Extract status from global state
  const { status, isStopping, isProcessing, isSaving } = recordingState;

  // Hooks
  const { hasMicrophone } = usePermissionCheck();
  const { setIsMeetingActive, isCollapsed: sidebarCollapsed, refetchMeetings } = useSidebar();
  const { modals, messages, showModal, hideModal } = useModalState(transcriptModelConfig);
  const { isRecordingDisabled, setIsRecordingDisabled } = useRecordingStateSync(isRecording, setIsRecordingState, setIsMeetingActive);
  const { handleRecordingStart } = useRecordingStart(isRecording, setIsRecordingState, showModal);

  // Get handleRecordingStop function and setIsStopping (state comes from global context)
  const { handleRecordingStop, setIsStopping } = useRecordingStop(
    setIsRecordingState,
    setIsRecordingDisabled
  );

  // Recovery hook
  const {
    recoverableMeetings,
    isLoading: isLoadingRecovery,
    isRecovering,
    checkForRecoverableTranscripts,
    recoverMeeting,
    loadMeetingTranscripts,
    deleteRecoverableMeeting
  } = useTranscriptRecovery();

  const router = useRouter();

  // meetingTitle is the only stable identifier before the meeting is saved
  // to SQLite. The backend only uses it for logging; the actual LLM call
  // is purely transcript-driven.
  useLiveNotes(meetingTitle ?? null);
  const { ask: askMeeting } = useLiveChat(meetingTitle ?? null);
  useCoach(meetingTitle ?? null);
  useSidePanelWindow();

  const { enabledForMeeting, panelMode } = useLiveNotesContext();
  const { enabledForMeeting: chatEnabledForMeeting } = useChatContext();
  const { enabledForMeeting: coachEnabledForMeeting } = useCoachContext();
  const showInlinePanel =
    recordingState.isRecording &&
    panelMode === 'inline' &&
    (enabledForMeeting || coachEnabledForMeeting);
  const showChatPanel = recordingState.isRecording && chatEnabledForMeeting;
  const { width: liveNotesWidth, handleProps, containerRef } = useHorizontalResize({
    storageKey: 'meetily.liveNotes.inlineWidth',
    defaultWidth: 360,
    minWidth: 260,
    minOpposite: 480,
  });

  useEffect(() => {
    // Track page view
    Analytics.trackPageView('home');
  }, []);

  // Recovery check, once each time Home opens (app start, or coming back from
  // another page). Deliberately NOT re-run on recording-status changes: a run
  // right after a stop could catch the meeting before its save finished and
  // offer it for recovery. Live status is read through a ref for the skip.
  const recordingActivityRef = useRef({ isRecording: recordingState.isRecording, status });
  recordingActivityRef.current = { isRecording: recordingState.isRecording, status };
  useEffect(() => {
    const performStartupChecks = async () => {
      try {
        // Skip while recording or while a stop is still being processed/saved.
        const activity = recordingActivityRef.current;
        if (activity.isRecording ||
          activity.status === RecordingStatus.STARTING ||
          activity.status === RecordingStatus.STOPPING ||
          activity.status === RecordingStatus.PROCESSING_TRANSCRIPTS ||
          activity.status === RecordingStatus.SAVING) {
          console.log('Skipping recovery check - recording in progress or processing');
          return;
        }

        // 1. Clean up old meetings (7+ days)
        try {
          await indexedDBService.deleteOldMeetings(7);
        } catch (error) {
          console.warn('⚠️ Failed to clean up old meetings:', error);
        }

        // 2. Clean up saved meetings (24+ hours after save)
        try {
          await indexedDBService.deleteSavedMeetings(24);
        } catch (error) {
          console.warn('⚠️ Failed to clean up saved meetings:', error);
        }

        // 3. Always check for recoverable meetings on startup
        // Don't skip based on sessionStorage - we need to check every time
        await checkForRecoverableTranscripts();
      } catch (error) {
        console.error('Failed to perform startup checks:', error);
      }
    };

    performStartupChecks();
  }, [checkForRecoverableTranscripts]);

  // Watch for recoverable meetings changes and show dialog once per session
  useEffect(() => {
    // Only show dialog if we have meetings and haven't shown it yet this session
    if (recoverableMeetings.length > 0) {
      const shownThisSession = sessionStorage.getItem('recovery_dialog_shown');
      if (!shownThisSession) {
        setShowRecoveryDialog(true);
        sessionStorage.setItem('recovery_dialog_shown', 'true');
      }
    }
  }, [recoverableMeetings]);

  // Handle recovery with toast notifications and navigation
  const handleRecovery = async (meetingId: string) => {
    try {
      const result = await recoverMeeting(meetingId);

      if (result.success) {
        toast.success('Meeting recovered successfully!', {
          description: result.audioRecoveryStatus?.status === 'success'
            ? 'Transcripts and audio recovered'
            : 'Transcripts recovered (no audio available)',
          action: result.meetingId ? {
            label: 'View Meeting',
            onClick: () => {
              router.push(`/meeting-details?id=${result.meetingId}`);
            }
          } : undefined,
          duration: 10000,
        });

        // Refresh sidebar to show the newly recovered meeting
        await refetchMeetings();

        // If no more recoverable meetings, clear session flag so dialog can show again
        if (recoverableMeetings.length === 0) {
          sessionStorage.removeItem('recovery_dialog_shown');
        }

        // Auto-navigate after a short delay
        if (result.meetingId) {
          setTimeout(() => {
            router.push(`/meeting-details?id=${result.meetingId}`);
          }, 2000);
        }
      }
    } catch (error) {
      toast.error('Failed to recover meeting', {
        description: error instanceof Error ? error.message : 'Unknown error occurred',
      });
      throw error;
    }
  };

  // Handle dialog close - clear session flag if no meetings left
  const handleDialogClose = () => {
    setShowRecoveryDialog(false);
    // If user closes dialog and there are no more meetings, clear the flag
    // This allows the dialog to show again next session if new meetings appear
    if (recoverableMeetings.length === 0) {
      sessionStorage.removeItem('recovery_dialog_shown');
    }
  };

  useEffect(() => {
    if (recordingState.isRecording) {
      const interval = setInterval(() => {
        setBarHeights(prev => {
          const newHeights = [...prev];
          newHeights[0] = Math.random() * 20 + 10 + 'px';
          newHeights[1] = Math.random() * 20 + 10 + 'px';
          newHeights[2] = Math.random() * 20 + 10 + 'px';
          return newHeights;
        });
      }, 300);

      return () => clearInterval(interval);
    }
  }, [recordingState.isRecording]);

  // Computed values using global status
  const isProcessingStop = status === RecordingStatus.PROCESSING_TRANSCRIPTS || isProcessing;

  return (
    <motion.div
      initial={{ opacity: 0, y: 20 }}
      animate={{ opacity: 1, y: 0 }}
      transition={{ duration: 0.3, ease: 'easeOut' }}
      className="flex flex-col h-screen bg-gray-50"
    >
      {/* All Modals supported*/}
      <SettingsModals
        modals={modals}
        messages={messages}
        onClose={hideModal}
      />

      {/* Recovery Dialog */}
      <TranscriptRecovery
        isOpen={showRecoveryDialog}
        onClose={handleDialogClose}
        recoverableMeetings={recoverableMeetings}
        onRecover={handleRecovery}
        onDelete={deleteRecoverableMeeting}
        onLoadPreview={loadMeetingTranscripts}
      />
      <div ref={containerRef} className="flex flex-1 overflow-hidden">
        <div className="flex-1 min-w-0 flex flex-col overflow-hidden">
          <TranscriptPanel
            isProcessingStop={isProcessingStop}
            isStopping={isStopping}
            showModal={showModal}
          />
        </div>

        {showInlinePanel && (
          <>
            <div
              {...handleProps}
              className="w-1 cursor-col-resize bg-gray-200 hover:bg-blue-300 transition-colors"
              role="separator"
              aria-orientation="vertical"
            />
            <div
              className="flex flex-col bg-white border-l border-gray-200"
              style={{ width: liveNotesWidth, flexShrink: 0 }}
            >
              <SidePanel inline />
            </div>
          </>
        )}

        {showChatPanel && (
          <div
            className="flex flex-col bg-white border-l border-gray-200"
            style={{ width: 380, flexShrink: 0 }}
          >
            <ChatPanel ask={askMeeting} />
          </div>
        )}

        {/* Recording controls - only show when permissions are granted or already recording and not showing status messages */}
        {(hasMicrophone || isRecording) &&
          status !== RecordingStatus.PROCESSING_TRANSCRIPTS &&
          status !== RecordingStatus.SAVING && (
            <div className="fixed bottom-12 left-0 right-0 z-10">
              <div
                className="flex justify-center pl-8 transition-[margin] duration-300"
                style={{
                  marginLeft: sidebarCollapsed ? '4rem' : '16rem'
                }}
              >
                <div className="w-2/3 max-w-[750px] flex flex-col items-center gap-2">
                  {!recordingState.isRecording && status !== RecordingStatus.STARTING && (
                    <div className="flex items-center gap-2">
                      <ProjectPicker disabled={isRecordingDisabled} />
                      <CoachContextButton disabled={isRecordingDisabled} />
                    </div>
                  )}
                  <div className="inline-flex items-center gap-2">
                    <LiveNotesPill isRecording={recordingState.isRecording} />
                    <ChatPill isRecording={recordingState.isRecording} />
                    <CoachPill isRecording={recordingState.isRecording} />
                    <InterruptGuardPill isRecording={recordingState.isRecording} />
                  </div>
                  <div className="bg-white rounded-full shadow-lg flex items-center">
                    <RecordingControls
                      isRecording={recordingState.isRecording}
                      onRecordingStop={(callApi = true) => handleRecordingStop(callApi)}
                      onRecordingStart={handleRecordingStart}
                      onTranscriptReceived={() => { }} // Not actually used by RecordingControls
                      onStopInitiated={() => setIsStopping(true)}
                      barHeights={barHeights}
                      onTranscriptionError={(message) => {
                        showModal('errorAlert', message);
                      }}
                      isRecordingDisabled={isRecordingDisabled}
                      isParentProcessing={isProcessingStop}
                      selectedDevices={selectedDevices}
                      meetingName={meetingTitle}
                    />
                  </div>
                </div>
              </div>
            </div>
          )}

        {/* Status Overlays - Processing and Saving */}
        <StatusOverlays
          isProcessing={status === RecordingStatus.PROCESSING_TRANSCRIPTS && !recordingState.isRecording}
          isSaving={status === RecordingStatus.SAVING}
          sidebarCollapsed={sidebarCollapsed}
        />
      </div>
    </motion.div>
  );
}
