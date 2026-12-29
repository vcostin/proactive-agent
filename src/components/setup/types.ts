// Mirrors `get_setup_overview` (src-tauri/src/commands/setup.rs).

export interface SetupComponent {
  id: string;
  title: string;
  purpose: string;
  /** The app cannot chat without it. */
  required: boolean;
  state: 'missing' | 'outdated' | 'ready';
  download_bytes: number;
  /** False when this OS has no download for it. */
  downloadable: boolean;
}

export interface ChatModelOption {
  id: string;
  name: string;
  description: string;
  size_bytes: number;
  recommended: boolean;
  /** null when the graphics memory is unknown. */
  fits: boolean | null;
  installed: boolean;
  path: string;
  partial_bytes: number;
}

export interface SetupOverview {
  components: SetupComponent[];
  chat_models: ChatModelOption[];
  preselected_model: string | null;
  gpu_memory_bytes: number | null;
  free_bytes: number | null;
  models_dir: string;
}
