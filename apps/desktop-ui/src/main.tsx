import { PermissionGate } from './components/PermissionGate';
import React from 'react';
import ReactDOM from 'react-dom/client';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { isTauriRuntime } from '@/lib/client';
import { PreviewWindow } from '@/components/PeerPreview';
import App from './App';
import './index.css';

interface ErrorBoundaryState {
  error: Error | null;
}

class RootErrorBoundary extends React.Component<
  { children: React.ReactNode },
  ErrorBoundaryState
> {
  constructor(props: { children: React.ReactNode }) {
    super(props);
    this.state = { error: null };
  }

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {
    return { error };
  }

  componentDidCatch(error: Error, info: React.ErrorInfo): void {
    console.error('[TunaKVM UI ErrorBoundary]', error, info.componentStack);
  }

  render() {
    if (this.state.error) {
      return (
        <div className="flex h-screen w-screen flex-col items-center justify-center bg-[#F9FAFB] p-6 text-[#111827] dark:bg-[#1E2025] dark:text-[#F3F4F6]">
          <div className="w-full max-w-md rounded-xl border border-red-200 bg-white p-5 shadow-sm dark:border-red-500/30 dark:bg-[#23262D]">
            <h2 className="text-base font-semibold text-red-600 dark:text-red-400">
              界面渲染异常（已自动拦截，后台服务不受影响）
            </h2>
            <p className="mt-2 break-all rounded-md bg-[#F4F5F7] p-2.5 font-mono text-xs text-[#374151] dark:bg-[#16181D] dark:text-[#D1D5DB]">
              {this.state.error.message || String(this.state.error)}
            </p>
            <div className="mt-4 flex justify-end gap-2">
              <button
                type="button"
                onClick={() => this.setState({ error: null })}
                className="rounded-lg border border-[#E5E7EB] px-3 py-1.5 text-xs font-medium hover:bg-[#F4F5F7] dark:border-[#343844] dark:hover:bg-[#2A2D36]"
              >
                重试渲染
              </button>
              <button
                type="button"
                onClick={() => window.location.reload()}
                className="rounded-lg bg-[#2563EB] px-3.5 py-1.5 text-xs font-medium text-white hover:bg-blue-700"
              >
                重新加载界面
              </button>
            </div>
          </div>
        </div>
      );
    }
    return this.props.children;
  }
}

const label = isTauriRuntime() ? getCurrentWindow().label : '';
const preview = /^preview-([a-f0-9]{64})$/i.exec(label);
ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <RootErrorBoundary>
      <PermissionGate>{preview?.[1] ? <PreviewWindow peer={preview[1]} /> : <App />}</PermissionGate>
    </RootErrorBoundary>
  </React.StrictMode>
);
