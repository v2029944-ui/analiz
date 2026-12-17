import {Component, type ErrorInfo, type ReactNode} from 'react';
import {recordError} from './diagnostics';

interface Props {
  children: ReactNode;
  label: 'навигация' | 'диаграмма';
  fallback: ReactNode;
  resetOn?: unknown;
}

export class WorkspaceBoundary extends Component<Props> {
  state = {failed: false, input: this.props.resetOn};

  static getDerivedStateFromError() {
    return {failed: true};
  }

  static getDerivedStateFromProps(props: Props, state: {input: unknown}) {
    return props.resetOn === state.input ? null : {failed: false, input: props.resetOn};
  }

  componentDidCatch(error: unknown, info: ErrorInfo) {
    recordError('caught', this.props.label, error, info.componentStack);
  }

  render() {
    return this.state.failed ? this.props.fallback : this.props.children;
  }
}
