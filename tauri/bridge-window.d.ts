interface TauriIpcChannel<Message> {
  onmessage: (message: Message) => void;
}

interface Window {
  __TAURI__?: {
    core: {
      invoke(command: string, args?: object): Promise<unknown>;
      Channel: new <Message>(onmessage?: (message: Message) => void) => TauriIpcChannel<Message>;
    };
    dialog: {
      open(options?: object): Promise<string | string[] | null>;
      save?(options?: object): Promise<string | null>;
    };
    event: {
      emit(name: string, payload?: unknown): Promise<void>;
    };
  };
  sharedWorkspace?: {
    state?: { workspace_token: string } | null;
    invoke(command: string, args: object): Promise<unknown>;
  };
  tauriOperations: { saves: number; reads: number; updating: boolean };
  desktopAPI: object;
}
