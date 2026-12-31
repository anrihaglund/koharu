import { QueryClientProvider } from '@tanstack/react-query'
import {
  act,
  fireEvent,
  render as testingRender,
  renderHook,
  screen,
  waitFor,
  within,
} from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { StrictMode, type ReactNode } from 'react'
import { describe, expect, it, vi } from 'vitest'

import { TitleBar } from '@/components/app/TitleBar'
import { WindowControls } from '@/components/app/WindowChrome'
import { CommitTextarea } from '@/components/controls/CommitTextarea'
import { ActivityCenter } from '@/components/editor/ActivityCenter'
import { CanvasCommandBar } from '@/components/editor/CanvasCommandBar'
import { Inspector } from '@/components/editor/Inspector'
import { PageRail } from '@/components/editor/PageRail'
import { ToolBar } from '@/components/editor/ToolBar'
import { SettingsPage } from '@/components/preferences/SettingsPage'
import { TranslationSection } from '@/components/preferences/TranslationSection'
import {
  fontsKey,
  pageKey,
  pagesKey,
  preparedPageKey,
  projectKey,
  queryClient,
  useCommand,
} from '@/lib/queries'
import { normalizeShortcuts, useKoharuStore } from '@/lib/store'
import * as canvasRuntime from '@koharu/bridge/canvas'
import {
  commands,
  type Layer,
  type PageSummary,
  type Preferences,
  type ProjectInfo,
} from '@koharu/bridge/protocol'
import { TooltipProvider } from '@koharu/ui/components/tooltip'

import { settle } from '../settle'

const nativeWindow = vi.hoisted(() => ({
  close: vi.fn(async () => undefined),
  isMaximized: vi.fn(async () => false),
  minimize: vi.fn(async () => undefined),
  onResized: vi.fn(async () => () => undefined),
  startResizeDragging: vi.fn(async () => undefined),
  toggleMaximize: vi.fn(async () => undefined),
}))

vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => nativeWindow }))

const emptyCredential = () => ({ configured: false, value: null, clear: false })

const textLayer: Layer = {
  type: 'text',
  angle_degrees: 0,
  id: 'element',
  parent: 'page',
  geometry: {
    points: [
      { x: 10, y: 20 },
      { x: 110, y: 20 },
      { x: 110, y: 70 },
      { x: 10, y: 70 },
    ],
  },
  visibility: { visible: true, opacity: 1 },
  content: {
    id: 'content',
    source: { text: 'こんにちは', language: 'ja' },
    translation: { text: 'Hello', language: null },
    role: null,
    source_region: null,
  },
  typography: {
    preferred_font: 'Noto Sans',
    font_weight: 400,
    font_style: 'normal',
    size: null,
    auto_fit: true,
    color: [0, 0, 0, 255],
    stroke_color: [255, 255, 255, 255],
    stroke_width: 0,
    alignment: 'Center',
    writing_mode: null,
    tracking: 0,
  },
  layout: 'paragraph',
  automatic_region: null,
}

const secondLayer: Layer = {
  ...textLayer,
  id: 'second',
  content: {
    ...textLayer.content,
    id: 'second-content',
    translation: { text: 'Second', language: null },
  },
}

const thirdLayer: Layer = {
  ...textLayer,
  id: 'third',
  content: {
    ...textLayer.content,
    id: 'third-content',
    translation: { text: 'Third', language: null },
  },
}

const artworkLayer: Layer = {
  type: 'artwork',
  id: 'artwork',
  parent: 'page',
  geometry: {
    points: [
      { x: 0, y: 0 },
      { x: 10, y: 0 },
      { x: 10, y: 10 },
      { x: 0, y: 10 },
    ],
  },
  visibility: { visible: true, opacity: 1 },
  image: 'source',
}

const preferences: Preferences = {
  pipeline: {
    detection: { model: 'koharu-layout-3' },
    ocr: { model: 'manga-ocr-charspot' },
    translation: {
      model: {
        provider: 'openai-compatible',
        model: 'gemma4-e2b-it',
        vision: true,
        reasoning: true,
      },
      generation: { vision: true, reasoning: false },
      instructions: null,
    },
    inpainting: { model: 'lama' },
    processor: {},
  },
  providers: {
    entries: [
      {
        name: 'OpenAI-compatible',
        config: {
          provider: 'openai-compatible',
          settings: { base_url: 'http://localhost:11434/v1' },
        },
        credential: emptyCredential(),
      },
    ],
  },
  typesetting: {
    font_families: ['Noto Sans'],
  },
  shortcuts: normalizeShortcuts(),
}

function installProject() {
  const page = {
    id: 'page',
    label: 'Page 1',
    size: { width: 1000, height: 1500 },
    layers: [textLayer],
  }
  queryClient.setQueryData(projectKey, {
    name: 'Book',
    revision: 1,
    active_page: 'page',
    can_undo: true,
    can_redo: false,
  })
  queryClient.setQueryData(pagesKey, [
    {
      id: 'page',
      label: 'Page 1',
      size: { width: 1000, height: 1500 },
      source_asset: 'source',
      layer_count: 1,
    },
  ])
  queryClient.setQueryData(pageKey, page)
  useKoharuStore.setState({
    preferences,
    translationModels: [
      {
        provider: 'openai-compatible',
        model: 'gemma4-e2b-it',
        name: 'Gemma 4 E2B Instruct',
        vision: true,
        reasoning: true,
      },
    ],
    selectedPages: ['page'],
    selectedLayers: ['element'],
    layerFrames: {
      element: { x: 10, y: 20, width: 100, height: 50, angle_degrees: 0 },
    },
  })
  vi.spyOn(commands, 'getPreferences').mockImplementation(
    async () => useKoharuStore.getState().preferences!,
  )
  vi.spyOn(commands, 'getTranslationModels').mockImplementation(async () => [
    ...useKoharuStore.getState().translationModels,
  ])
}

function render(ui: ReactNode) {
  return testingRender(<QueryClientProvider client={queryClient}>{ui}</QueryClientProvider>)
}

function SettingsNavigationHarness() {
  const settingsOpen = useKoharuStore((state) => state.settingsOpen)
  return settingsOpen ? <SettingsPage /> : <CanvasCommandBar />
}

describe('greenfield editor', () => {
  it('registers one native resize listener in React strict mode', async () => {
    const unlisten = vi.fn()
    nativeWindow.onResized.mockClear()
    nativeWindow.onResized.mockResolvedValueOnce(unlisten)

    const view = render(
      <StrictMode>
        <WindowControls />
      </StrictMode>,
    )

    await waitFor(() => expect(nativeWindow.onResized).toHaveBeenCalledTimes(1))
    view.unmount()
    await waitFor(() => expect(unlisten).toHaveBeenCalledTimes(1))
  })

  it('starts native resize dragging from every frameless window edge', () => {
    nativeWindow.startResizeDragging.mockClear()
    const view = render(<WindowControls />)
    const directions = [
      'North',
      'South',
      'East',
      'West',
      'NorthEast',
      'NorthWest',
      'SouthEast',
      'SouthWest',
    ]

    for (const direction of directions) {
      fireEvent.pointerDown(
        view.container.querySelector(`[data-window-resize-handle="${direction}"]`)!,
        { button: 0 },
      )
    }

    expect(nativeWindow.startResizeDragging.mock.calls).toEqual(
      directions.map((direction) => [direction]),
    )
  })

  it('removes resize handles while the window is maximized', async () => {
    nativeWindow.isMaximized.mockResolvedValueOnce(true)
    const view = render(<WindowControls />)

    await waitFor(() =>
      expect(view.container.querySelector('[data-window-resize-handle]')).not.toBeInTheDocument(),
    )
  })

  it('shows import activity and prevents duplicate imports', async () => {
    const user = userEvent.setup()
    installProject()
    let finishImport: (() => void) | undefined
    const importPages = vi.spyOn(commands, 'import').mockImplementation(
      () =>
        new Promise<null>((resolve) => {
          finishImport = () => resolve(null)
        }),
    )
    render(
      <>
        <TitleBar />
        <PageRail />
        <ActivityCenter />
      </>,
    )

    expect(screen.getByText('/')).toHaveClass('mx-2')
    expect(screen.queryByRole('button', { name: 'Import pages' })).not.toBeInTheDocument()
    await user.click(screen.getByRole('menuitem', { name: 'File' }))
    await user.hover(await screen.findByRole('menuitem', { name: 'Import Pages' }))
    fireEvent.click(await screen.findByRole('menuitem', { name: 'Files…' }))

    expect(await screen.findByRole('status')).toHaveTextContent('Importing pages…')
    expect(screen.getByRole('complementary', { name: 'Activity' })).toBeInTheDocument()
    expect(importPages).toHaveBeenCalledTimes(1)

    await user.click(screen.getByRole('menuitem', { name: 'File' }))
    expect(await screen.findByRole('menuitem', { name: 'Importing pages…' })).toHaveAttribute(
      'aria-disabled',
      'true',
    )

    finishImport?.()
    await waitFor(() => expect(screen.queryByRole('status')).not.toBeInTheDocument())
  })

  it.each(['png', 'psd', 'cbz'] as const)(
    'shows %s export activity and prevents duplicate exports',
    async (format) => {
      const user = userEvent.setup()
      installProject()
      let finishExport: (() => void) | undefined
      const exportProject = vi.spyOn(commands, 'export').mockImplementation(
        () =>
          new Promise<null>((resolve) => {
            finishExport = () => resolve(null)
          }),
      )
      render(
        <>
          <TitleBar />
          <ActivityCenter />
        </>,
      )

      expect(screen.queryByRole('complementary', { name: 'Activity' })).not.toBeInTheDocument()
      await user.click(screen.getByRole('menuitem', { name: 'File' }))
      await user.hover(await screen.findByRole('menuitem', { name: 'Export Project' }))
      fireEvent.click(await screen.findByRole('menuitem', { name: `${format.toUpperCase()}…` }))

      expect(await screen.findByRole('status')).toHaveTextContent('Export Project')
      expect(exportProject).toHaveBeenCalledExactlyOnceWith(format)
      await user.click(screen.getByRole('menuitem', { name: 'File' }))
      expect(await screen.findByRole('menuitem', { name: 'Export Project' })).toHaveAttribute(
        'aria-disabled',
        'true',
      )

      await act(async () => finishExport?.())
      await waitFor(() =>
        expect(screen.queryByRole('complementary', { name: 'Activity' })).not.toBeInTheDocument(),
      )
      expect(await screen.findByRole('menuitem', { name: 'Export Project' })).not.toHaveAttribute(
        'aria-disabled',
        'true',
      )
    },
  )

  it.each([
    { command: 'import', menu: 'Import Pages', choice: 'Files…', pending: 'Importing pages…' },
    { command: 'export', menu: 'Export Project', choice: 'CBZ…', pending: 'Export Project' },
  ] as const)(
    'clears $command activity after failure',
    async ({ command, menu, choice, pending }) => {
      const user = userEvent.setup()
      installProject()
      let fail: ((error: Error) => void) | undefined
      vi.spyOn(commands, command).mockImplementation(
        () =>
          new Promise<null>((_resolve, reject) => {
            fail = reject
          }),
      )
      render(
        <>
          <TitleBar />
          <ActivityCenter />
        </>,
      )

      await user.click(screen.getByRole('menuitem', { name: 'File' }))
      await user.hover(await screen.findByRole('menuitem', { name: menu }))
      fireEvent.click(await screen.findByRole('menuitem', { name: choice }))
      expect(await screen.findByRole('status')).toHaveTextContent(pending)

      await user.click(screen.getByRole('menuitem', { name: 'File' }))
      await act(async () => fail?.(new Error('File operation failed')))
      await waitFor(() =>
        expect(screen.queryByRole('complementary', { name: 'Activity' })).not.toBeInTheDocument(),
      )
      expect(await screen.findByRole('menuitem', { name: menu })).not.toHaveAttribute(
        'aria-disabled',
        'true',
      )
    },
  )

  it('hides the File menu until a project is open', async () => {
    vi.spyOn(commands, 'getProject').mockResolvedValue(null)
    queryClient.setQueryData(projectKey, null)
    render(<TitleBar />)

    expect(screen.queryByRole('menuitem', { name: 'File' })).not.toBeInTheDocument()
  })

  it('edits a page from a dialog with Delete left of Rename and no actions menu', async () => {
    const user = userEvent.setup()
    installProject()
    const rename = vi.spyOn(commands, 'renamePage').mockResolvedValue(null)
    const remove = vi.spyOn(commands, 'deletePages').mockResolvedValue(null)
    render(<PageRail />)

    expect(screen.queryByRole('button', { name: /Actions for/ })).not.toBeInTheDocument()

    fireEvent.doubleClick(screen.getByText('Page 1').closest('article')!)
    const dialog = await screen.findByRole('dialog', { name: 'Edit page' })
    const buttons = within(dialog)
      .getAllByRole('button')
      .map((button) => button.textContent)
    expect(buttons.indexOf('Delete')).toBeGreaterThanOrEqual(0)
    expect(buttons.indexOf('Delete')).toBeLessThan(buttons.indexOf('Rename'))

    await user.clear(within(dialog).getByRole('textbox', { name: 'Page name' }))
    await user.type(within(dialog).getByRole('textbox', { name: 'Page name' }), 'Cover')
    await user.click(within(dialog).getByRole('button', { name: 'Rename' }))
    await waitFor(() => expect(rename).toHaveBeenCalledWith('page', 'Cover'))
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument())

    fireEvent.doubleClick(screen.getByText('Page 1').closest('article')!)
    await user.click(await screen.findByRole('button', { name: 'Delete' }))
    await waitFor(() => expect(remove).toHaveBeenCalledWith(['page']))
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument())
  })

  it('shows how many pages are selected', async () => {
    installProject()
    act(() => {
      useKoharuStore.setState({ selectedPages: ['page-1'] })
    })
    render(<PageRail />)

    // One page behaves like acting on the active page, so it is not worth
    // announcing.
    expect(screen.queryByRole('status')).not.toBeInTheDocument()

    act(() => {
      useKoharuStore.setState({ selectedPages: ['page-1', 'page-2', 'page-3'] })
    })

    // A status region, so the count reaches assistive technology when it
    // changes rather than only being visible.
    expect(await screen.findByRole('status')).toHaveTextContent('3 selected')
  })

  it('loads page thumbnails into the filmstrip', async () => {
    installProject()
    const thumbnail = vi.spyOn(commands, 'getThumbnail').mockResolvedValue([1])
    render(<PageRail />)
    await waitFor(() => expect(thumbnail).toHaveBeenCalledWith('page'))
    expect(await screen.findByRole('img', { name: 'Page 1' })).toHaveAttribute(
      'src',
      'blob:koharu-thumbnail',
    )
    expect(screen.queryByText('01')).not.toBeInTheDocument()
  })

  it('reorders pages from the hover move arrows', async () => {
    installProject()
    const summaries: PageSummary[] = [
      {
        id: 'page',
        label: 'Page 1',
        size: { width: 1000, height: 1500 },
        source_asset: null,
        layer_count: 0,
      },
      {
        id: 'page-2',
        label: 'Page 2',
        size: { width: 1000, height: 1500 },
        source_asset: null,
        layer_count: 0,
      },
    ]
    queryClient.setQueryData(pagesKey, summaries)
    vi.spyOn(commands, 'getPages').mockResolvedValue(summaries)
    const movePage = vi.spyOn(commands, 'movePage').mockResolvedValue(null)
    render(<PageRail />)

    // Only the selected page offers the arrows.
    expect(screen.getByRole('button', { name: 'Move Page 1 up' })).toBeDisabled()
    expect(screen.getByRole('button', { name: 'Move Page 1 down' })).toBeEnabled()
    expect(screen.queryByRole('button', { name: /^Move Page 2/ })).not.toBeInTheDocument()

    fireEvent.click(screen.getByRole('button', { name: 'Move Page 1 down' }))
    await waitFor(() => expect(movePage).toHaveBeenCalledWith('page', 1))

    act(() => {
      useKoharuStore.setState({ selectedPages: ['page-2'] })
    })
    expect(screen.getByRole('button', { name: 'Move Page 2 up' })).toBeEnabled()
  })

  it('keeps rapid page switches on the latest native selection', async () => {
    installProject()
    const pages = [
      { id: 'page', label: 'Page 1', size: { width: 1000, height: 1500 }, layers: [] },
      {
        id: 'page-2',
        label: 'Page 2',
        size: { width: 1000, height: 1500 },
        layers: [],
      },
      {
        id: 'page-3',
        label: 'Page 3',
        size: { width: 1000, height: 1500 },
        layers: [],
      },
    ]
    queryClient.setQueryData(
      pagesKey,
      pages.map((page) => ({
        id: page.id,
        label: page.label,
        size: page.size,
        source_asset: null,
        layer_count: 0,
      })),
    )
    vi.spyOn(canvasRuntime, 'showCanvasPage').mockReturnValue(false)
    const pending = new Map<
      string,
      (selection: Awaited<ReturnType<typeof commands.selectPage>>) => void
    >()
    const selectPage = vi.spyOn(commands, 'selectPage').mockImplementation(
      (page) =>
        new Promise((resolve) => {
          pending.set(page, resolve)
        }),
    )
    render(<PageRail />)

    fireEvent.click(screen.getByText('Page 2').closest('article')!)
    expect(selectPage).toHaveBeenLastCalledWith('page-2')

    fireEvent.click(screen.getByText('Page 3').closest('article')!)
    expect(selectPage).toHaveBeenLastCalledWith('page-3')

    await act(async () => {
      pending.get('page-3')!({
        project: {
          name: 'Book',
          revision: 1,
          active_page: 'page-3',
          can_undo: true,
          can_redo: false,
        },
        page: pages[2]!,
      })
      await Promise.resolve()
    })
    await act(async () => {
      pending.get('page-2')!({
        project: {
          name: 'Book',
          revision: 1,
          active_page: 'page-2',
          can_undo: true,
          can_redo: false,
        },
        page: pages[1]!,
      })
      await Promise.resolve()
    })

    expect(queryClient.getQueryData<{ active_page: string }>(projectKey)?.active_page).toBe(
      'page-3',
    )
    expect(queryClient.getQueryData<{ id: string }>(pageKey)?.id).toBe('page-3')
  })

  it('lets a cached canvas frame paint before synchronizing native page state', async () => {
    installProject()
    queryClient.setQueryData(pagesKey, [
      ...(queryClient.getQueryData<PageSummary[]>(pagesKey) ?? []),
      {
        id: 'page-2',
        label: 'Page 2',
        size: { width: 1000, height: 1500 },
        source_asset: null,
        layer_count: 0,
      },
    ])
    vi.spyOn(canvasRuntime, 'showCanvasPage').mockReturnValue(true)
    const selectPage = vi.spyOn(commands, 'selectPage')
    let paint: FrameRequestCallback | undefined
    vi.spyOn(window, 'requestAnimationFrame').mockImplementation((callback) => {
      paint = callback
      return 1
    })
    render(<PageRail />)

    fireEvent.click(screen.getByText('Page 2').closest('article')!)

    expect(selectPage).not.toHaveBeenCalled()
    await act(async () => {
      paint?.(performance.now())
      await new Promise((resolve) => setTimeout(resolve, 0))
    })
    expect(selectPage).toHaveBeenCalledWith('page-2')
  })

  it('prefetches an inactive page on pointer intent and caches its preparation', async () => {
    installProject()
    const page = {
      id: 'page-2',
      label: 'Page 2',
      size: { width: 1000, height: 1500 },
      layers: [],
    }
    queryClient.setQueryData(pagesKey, [
      ...(queryClient.getQueryData<PageSummary[]>(pagesKey) ?? []),
      {
        id: page.id,
        label: page.label,
        size: page.size,
        source_asset: null,
        layer_count: 0,
      },
    ])
    const prepared = { revision: 1, page }
    const prefetch = vi.spyOn(canvasRuntime, 'prefetchCanvasPages').mockResolvedValue([prepared])
    const selectPage = vi.spyOn(commands, 'selectPage')
    render(<PageRail />)

    fireEvent.pointerEnter(screen.getByText('Page 2').closest('article')!)

    await waitFor(() => expect(prefetch).toHaveBeenCalledWith(['page-2']))
    await waitFor(() =>
      expect(queryClient.getQueryData(preparedPageKey('page-2'))).toEqual(prepared),
    )
    expect(selectPage).not.toHaveBeenCalled()
  })

  it('deduplicates page intent within a project revision and retries on a newer revision', async () => {
    installProject()
    const page = {
      id: 'page-2',
      label: 'Page 2',
      size: { width: 1000, height: 1500 },
      layers: [],
    }
    queryClient.setQueryData(pagesKey, [
      ...(queryClient.getQueryData<PageSummary[]>(pagesKey) ?? []),
      {
        id: page.id,
        label: page.label,
        size: page.size,
        source_asset: null,
        layer_count: 0,
      },
    ])
    const prefetch = vi
      .spyOn(canvasRuntime, 'prefetchCanvasPages')
      .mockResolvedValueOnce([{ revision: 1, page }])
      .mockResolvedValueOnce([{ revision: 2, page }])
    render(<PageRail />)
    const item = screen.getByText('Page 2').closest('article')!

    fireEvent.pointerEnter(item)
    fireEvent.focus(item)
    await waitFor(() => expect(prefetch).toHaveBeenCalledTimes(1))
    fireEvent.pointerEnter(item)
    expect(prefetch).toHaveBeenCalledTimes(1)

    queryClient.setQueryData(projectKey, {
      ...queryClient.getQueryData<ProjectInfo>(projectKey)!,
      revision: 2,
    })
    fireEvent.focus(item)

    await waitFor(() => expect(prefetch).toHaveBeenCalledTimes(2))
    expect(prefetch).toHaveBeenLastCalledWith(['page-2'])
  })

  it('switches tools and applies typography from the contextual inspector', async () => {
    const user = userEvent.setup()
    installProject()
    const setTypography = vi.spyOn(commands, 'setTypography').mockResolvedValue(null)
    render(
      <TooltipProvider>
        <ToolBar />
        <Inspector />
      </TooltipProvider>,
    )

    fireEvent.click(screen.getByRole('button', { name: 'Brush' }))
    expect(useKoharuStore.getState().tool).toBe('draw')
    fireEvent.click(screen.getByRole('button', { name: 'Text' }))
    expect(screen.getByTestId('type-inspector')).toBeInTheDocument()
    expect(screen.getByTestId('type-font-picker')).toHaveTextContent('Noto Sans')
    expect(screen.getByTestId('type-size')).toHaveValue('')
    expect(screen.getByTestId('type-size')).toHaveAttribute('placeholder', 'Auto')
    expect(screen.getByRole('button', { name: 'Auto' })).toHaveAttribute('aria-pressed', 'true')
    expect(screen.getByRole('button', { name: 'Vertical' })).toHaveAttribute(
      'aria-pressed',
      'false',
    )
    await user.clear(screen.getByTestId('type-size'))
    await user.type(screen.getByTestId('type-size'), '18')
    await user.tab()
    await waitFor(() =>
      expect(setTypography).toHaveBeenCalledWith(
        expect.arrayContaining([
          expect.objectContaining({
            layer: 'element',
            typography: expect.objectContaining({ size: 18, writing_mode: null }),
          }),
        ]),
      ),
    )
  })

  it('defaults vertical text alignment to top and maps end to bottom', async () => {
    const user = userEvent.setup()
    installProject()
    queryClient.setQueryData(pageKey, (page: { layers: Layer[] }) => ({
      ...page,
      layers: page.layers.map((layer) =>
        layer.type === 'text'
          ? {
              ...layer,
              typography: { ...layer.typography, alignment: null, writing_mode: 'Vertical' },
            }
          : layer,
      ),
    }))
    const setTypography = vi.spyOn(commands, 'setTypography').mockResolvedValue(null)
    render(<Inspector />)

    expect(screen.getByRole('button', { name: 'Align top' })).toHaveAttribute(
      'aria-pressed',
      'true',
    )
    await user.click(screen.getByRole('button', { name: 'Align bottom' }))
    await waitFor(() =>
      expect(setTypography).toHaveBeenCalledWith([
        expect.objectContaining({
          layer: 'element',
          typography: expect.objectContaining({ alignment: 'End', writing_mode: 'Vertical' }),
        }),
      ]),
    )
  })

  it('adjusts brush size from the toolbar popover', async () => {
    const user = userEvent.setup()
    installProject()
    useKoharuStore.setState({ tool: 'draw' })
    render(
      <TooltipProvider>
        <ToolBar />
      </TooltipProvider>,
    )

    await user.click(screen.getByRole('button', { name: 'Brush size: 48 pixels' }))
    expect(screen.getByRole('textbox', { name: 'Brush size' })).toHaveValue('48')

    await user.click(screen.getByRole('button', { name: 'Increase brush size' }))
    expect(useKoharuStore.getState().brush.diameter).toBe(49)
  })

  it('gives a borderless text a 0.5 border when its color is picked', async () => {
    const user = userEvent.setup()
    installProject()
    const setTypography = vi.spyOn(commands, 'setTypography').mockResolvedValue(null)
    render(<Inspector />)

    await user.click(screen.getByRole('button', { name: 'Border color' }))
    expect(screen.queryByRole('button', { name: 'Transparent' })).not.toBeInTheDocument()
    expect(screen.getByRole('textbox', { name: 'Width' })).toHaveValue('0')
    fireEvent.change(screen.getByRole('textbox', { name: 'Hex color code' }), {
      target: { value: '#FF0000' },
    })
    await waitFor(() =>
      expect(setTypography).toHaveBeenCalledWith([
        expect.objectContaining({
          layer: 'element',
          typography: expect.objectContaining({
            stroke_color: [255, 0, 0, 255],
            stroke_width: 0.5,
          }),
        }),
      ]),
    )
  })

  it('ends a transparent border when the border width changes', async () => {
    const user = userEvent.setup()
    installProject()
    queryClient.setQueryData(pageKey, (page: { layers: Layer[] }) => ({
      ...page,
      layers: page.layers.map((layer) =>
        layer.type === 'text'
          ? {
              ...layer,
              typography: { ...layer.typography, stroke_color: [255, 0, 0, 0], stroke_width: 2 },
            }
          : layer,
      ),
    }))
    const setTypography = vi.spyOn(commands, 'setTypography').mockResolvedValue(null)
    render(<Inspector />)

    await user.click(screen.getByRole('button', { name: 'Border color' }))
    await user.click(screen.getByRole('button', { name: 'Increase border width' }))
    await waitFor(() =>
      expect(setTypography).toHaveBeenCalledWith([
        expect.objectContaining({
          layer: 'element',
          typography: expect.objectContaining({
            stroke_color: [255, 0, 0, 255],
            stroke_width: 2.5,
          }),
        }),
      ]),
    )
  })

  it('toggles bold and italic using the faces available for the selected font family', async () => {
    const user = userEvent.setup()
    installProject()
    const setTypography = vi.spyOn(commands, 'setTypography').mockResolvedValue(null)
    queryClient.setQueryData(fontsKey, [
      {
        name: 'Noto Sans',
        metadata: {
          primary_script: 'latn',
          scripts: ['latn'],
          languages: ['en'],
          category: 'SANS_SERIF',
          classifications: ['sans-serif'],
          use_cases: ['body-text'],
        },
        sources: ['system'],
        faces: [
          {
            postscript_name: 'NotoSans-Regular',
            weight: 400,
            weight_range: null,
            style: 'normal',
          },
          {
            postscript_name: 'NotoSans-Bold',
            weight: 700,
            weight_range: null,
            style: 'normal',
          },
          {
            postscript_name: 'NotoSans-Italic',
            weight: 400,
            weight_range: null,
            style: 'italic',
          },
        ],
      },
    ])
    const { unmount } = render(<Inspector />)

    expect(screen.queryByRole('combobox', { name: 'Font weight' })).not.toBeInTheDocument()
    expect(screen.queryByRole('combobox', { name: 'Font style' })).not.toBeInTheDocument()
    const bold = screen.getByRole('button', { name: 'Bold' })
    expect(bold).toHaveAttribute('aria-pressed', 'false')
    await user.click(bold)
    await waitFor(() =>
      expect(setTypography).toHaveBeenCalledWith([
        expect.objectContaining({
          layer: 'element',
          typography: expect.objectContaining({ font_style: 'normal', font_weight: 700 }),
        }),
      ]),
    )

    unmount()
    setTypography.mockClear()
    render(<Inspector />)
    await user.click(screen.getByRole('button', { name: 'Italic' }))
    await waitFor(() =>
      expect(setTypography).toHaveBeenCalledWith([
        expect.objectContaining({
          layer: 'element',
          typography: expect.objectContaining({ font_style: 'italic', font_weight: 400 }),
        }),
      ]),
    )
  })

  it('debounces layer text editing and flushes it when focus leaves the field', async () => {
    installProject()
    const save = vi.spyOn(commands, 'setSourceText').mockResolvedValue(null)
    render(<Inspector />)
    const layer = screen.getByRole('button', { name: 'Edit Hello' })
    expect(screen.getByTestId('edit-source-element')).toBeInTheDocument()
    fireEvent.click(layer)
    expect(screen.queryByTestId('edit-source-element')).not.toBeInTheDocument()
    fireEvent.click(layer)
    const source = screen.getByTestId('edit-source-element')
    fireEvent.change(source, { target: { value: 'corrected OCR' } })
    fireEvent.blur(source)
    await waitFor(() => expect(save).toHaveBeenCalledWith('element', 'corrected OCR'))
  })

  it('commits text typed back to what it was before the save returns', () => {
    vi.useFakeTimers()
    const commit = vi.fn()
    render(<CommitTextarea aria-label='Words' value='a' onCommit={commit} />)
    const field = screen.getByLabelText('Words')

    fireEvent.change(field, { target: { value: 'ab' } })
    act(() => vi.advanceTimersByTime(400))
    fireEvent.change(field, { target: { value: 'a' } })
    act(() => vi.advanceTimersByTime(400))

    // Before asserting, so that a failure leaves the other tests real timers.
    vi.useRealTimers()
    expect(commit.mock.calls).toEqual([['ab'], ['a']])
  })

  it('commits a pending edit when its field goes away', () => {
    const commit = vi.fn()
    const { unmount } = render(<CommitTextarea aria-label='Words' value='a' onCommit={commit} />)

    fireEvent.change(screen.getByLabelText('Words'), { target: { value: 'ab' } })
    unmount()

    expect(commit.mock.calls).toEqual([['ab']])
  })

  it('puts what was typed before the translation field existed into it', async () => {
    installProject()
    const commit = vi.spyOn(commands, 'setTranslation').mockResolvedValue(null)
    act(() => {
      useKoharuStore.setState({ translationFocus: 'element', typeahead: 'Hi ' })
    })
    const { unmount } = render(<Inspector />)

    const translation = screen.getByTestId<HTMLTextAreaElement>('edit-translation-element')
    await waitFor(() => expect(translation.value).toContain('Hi '))
    expect(useKoharuStore.getState().typeahead).toBeNull()
    unmount()
    expect(commit).toHaveBeenCalledWith('element', translation.value)
  })

  it('lists the tools in their order', () => {
    installProject()
    render(
      <TooltipProvider>
        <ToolBar />
      </TooltipProvider>,
    )

    expect(screen.getAllByRole('button').map((tool) => tool.getAttribute('aria-label'))).toEqual([
      'Select',
      'Text',
      'OCR Brush',
      'Brush',
      'Texture Brush',
      'Clone Brush',
      'Eraser',
      'Remove',
      'Color Picker',
      'Pan',
    ])
  })

  it('sets letter spacing picked from its list', async () => {
    installProject()
    const user = userEvent.setup()
    useKoharuStore.setState({ selectedLayers: ['element'] })
    const apply = vi.spyOn(commands, 'setTypography').mockResolvedValue(null)
    render(<Inspector />)

    const spacing = screen.getByTestId('type-spacing')
    expect(spacing).toHaveValue('')
    expect(spacing).toHaveAttribute('placeholder', 'Auto')
    await user.type(spacing, '{ArrowDown}')
    await waitFor(() =>
      expect(apply).toHaveBeenCalledWith([
        { layer: 'element', typography: expect.objectContaining({ tracking: -5 }) },
      ]),
    )
    await settle()
    await user.clear(spacing)
    await user.type(spacing, '0')
    await user.tab()
    expect(spacing).toHaveValue('')

    await user.click(screen.getByRole('button', { name: 'Choose letter spacing' }))
    expect(screen.queryByRole('menuitemradio', { name: '0' })).not.toBeInTheDocument()
    expect(await screen.findByRole('menuitemradio', { name: 'Auto' })).toBeChecked()
    await user.click(await screen.findByRole('menuitemradio', { name: '-50' }))

    await waitFor(() =>
      expect(apply).toHaveBeenCalledWith([
        { layer: 'element', typography: expect.objectContaining({ tracking: -50 }) },
      ]),
    )
    await settle()
  })

  it('focuses the translation field of a freshly created text layer', async () => {
    installProject()
    act(() => {
      useKoharuStore.setState({ translationFocus: 'element' })
    })
    render(<Inspector />)

    const translation = screen.getByTestId('edit-translation-element')
    await waitFor(() => expect(translation).toHaveFocus())
    expect(useKoharuStore.getState().translationFocus).toBeNull()
  })

  it('clears an uncommitted size draft when the selection switches to another auto layer', async () => {
    installProject()
    queryClient.setQueryData(pageKey, (page: { layers: Layer[] }) => ({
      ...page,
      layers: [...page.layers, secondLayer],
    }))
    render(<Inspector />)
    await settle()

    // Both layers are on auto, so switching between them changes no size
    // props — the draft must still not leak from one layer to the other
    // (canvas-click selection swaps layers inside one batched render).
    const size = screen.getByTestId('type-size')
    fireEvent.change(size, { target: { value: '144' } })
    expect(size).toHaveValue('144')

    act(() => {
      useKoharuStore.setState({ selectedLayers: ['second'] })
    })
    expect(screen.getByTestId('type-size')).toHaveValue('')
    expect(screen.getByTestId('type-size')).toHaveAttribute('placeholder', 'Auto')
  })

  it('shows actual layers with only the useful text-role distinction', async () => {
    installProject()
    queryClient.setQueryData(pageKey, (page: { layers: Layer[] }) => ({
      ...page,
      layers: [
        ...page.layers.map((layer) =>
          layer.type === 'text'
            ? { ...layer, content: { ...layer.content, role: 'dev.koharu.text.onomatopoeia' } }
            : layer,
        ),
        {
          ...textLayer,
          id: 'dialogue',
          content: {
            ...textLayer.content,
            id: 'dialogue-content',
            translation: { text: 'Dialogue line', language: null },
            role: 'dev.koharu.text.dialogue',
          },
        },
        {
          ...textLayer,
          id: 'free-text',
          content: {
            ...textLayer.content,
            id: 'free-text-content',
            translation: { text: 'Caption', language: null },
            role: 'dev.koharu.text.free-text',
          },
        },
      ],
    }))
    render(<Inspector />)
    await settle()

    expect(screen.queryByRole('button', { name: /Filter layers by type/ })).not.toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Edit Hello' })).toHaveTextContent('Text')
    expect(screen.getByRole('button', { name: 'Edit Dialogue line' })).toHaveTextContent('Dialogue')
    expect(screen.getByRole('button', { name: 'Edit Caption' })).toHaveTextContent('Free text')
    expect(screen.queryByText('Onomatopoeia')).not.toBeInTheDocument()
  })

  const textGroupLayer: Layer = {
    type: 'group',
    id: 'text-group',
    parent: 'page',
    visibility: { visible: true, opacity: 1 },
    name: 'Text',
    role: 'text',
  }

  const cleanupLayer: Layer = {
    type: 'raster',
    id: 'cleanup',
    parent: 'page',
    visibility: { visible: true, opacity: 1 },
    image: null,
    name: 'Cleanup',
    kind: 'cleanup',
  }

  function installGroupFixture() {
    installProject()
    queryClient.setQueryData(pageKey, (page: { layers: Layer[] }) => ({
      ...page,
      layers: [cleanupLayer, textGroupLayer, { ...textLayer, parent: 'text-group' }],
    }))
    act(() => {
      useKoharuStore.setState({ selectedLayers: [] })
    })
  }

  it('keeps the Text group and Cleanup rows static when selected', async () => {
    installGroupFixture()
    render(<Inspector />)
    await settle()

    for (const name of ['Edit Text', 'Edit Cleanup']) {
      const row = screen.getByRole('button', { name })
      expect(row).not.toHaveAttribute('aria-expanded')
      fireEvent.click(row)
      expect(row).not.toHaveAttribute('aria-expanded')
      // Nothing opens under the row, so it keeps its height.
      expect(row.closest('[data-expanded]')?.children).toHaveLength(1)
    }
  })

  it('deletes the Text group like any other layer', async () => {
    installGroupFixture()
    const remove = vi.spyOn(commands, 'deleteLayers').mockResolvedValue(null)
    act(() => {
      useKoharuStore.setState({ selectedLayers: ['text-group', 'element'] })
    })
    render(<Inspector />)

    fireEvent.click(screen.getByRole('button', { name: 'Edit Text' }))
    fireEvent.click(await screen.findByRole('button', { name: 'Delete Text' }))
    await waitFor(() => expect(remove).toHaveBeenCalledWith(['text-group']))
    await waitFor(() => expect(useKoharuStore.getState().selectedLayers).toEqual([]))
  })

  function installLayerSelectionFixture() {
    installProject()
    queryClient.setQueryData(pageKey, (page: { layers: Layer[] }) => ({
      ...page,
      layers: [...page.layers, secondLayer, artworkLayer, thirdLayer],
    }))
  }

  it('toggles layers in the selection with ctrl-click', async () => {
    installLayerSelectionFixture()
    render(<Inspector />)
    await settle()

    expect(useKoharuStore.getState().selectedLayers).toEqual(['element'])
    fireEvent.click(screen.getByRole('button', { name: 'Edit Second' }), { ctrlKey: true })
    expect(useKoharuStore.getState().selectedLayers).toEqual(['element', 'second'])
    fireEvent.click(screen.getByRole('button', { name: 'Edit Hello' }), { ctrlKey: true })
    expect(useKoharuStore.getState().selectedLayers).toEqual(['second'])
    fireEvent.click(screen.getByRole('button', { name: 'Edit Second' }), { ctrlKey: true })
    expect(useKoharuStore.getState().selectedLayers).toEqual([])
  })

  it('toggles layers in the selection with meta-click', async () => {
    installLayerSelectionFixture()
    render(<Inspector />)
    await settle()

    fireEvent.click(screen.getByRole('button', { name: 'Edit Second' }), { metaKey: true })
    expect(useKoharuStore.getState().selectedLayers).toEqual(['element', 'second'])
    fireEvent.click(screen.getByRole('button', { name: 'Edit Second' }), { metaKey: true })
    expect(useKoharuStore.getState().selectedLayers).toEqual(['element'])
  })

  it('selects a display range with shift-click, skipping locked layers', async () => {
    installLayerSelectionFixture()
    render(<Inspector />)
    await settle()

    fireEvent.click(screen.getByRole('button', { name: 'Edit Third' }))
    expect(useKoharuStore.getState().selectedLayers).toEqual(['third'])
    fireEvent.click(screen.getByRole('button', { name: 'Edit Hello' }), { shiftKey: true })
    expect(useKoharuStore.getState().selectedLayers).toEqual(['third', 'second', 'element'])
  })

  it('unions a shift range with the existing selection when ctrl is held', async () => {
    installLayerSelectionFixture()
    render(<Inspector />)
    await settle()

    fireEvent.click(screen.getByRole('button', { name: 'Edit Second' }))
    fireEvent.click(screen.getByRole('button', { name: 'Edit Third' }), {
      ctrlKey: true,
      shiftKey: true,
    })
    expect(useKoharuStore.getState().selectedLayers).toEqual(['second', 'third'])
  })

  it('falls back to single selection when shift-clicking without an anchor', async () => {
    installLayerSelectionFixture()
    render(<Inspector />)
    await settle()

    fireEvent.click(screen.getByRole('button', { name: 'Edit Third' }), { shiftKey: true })
    expect(useKoharuStore.getState().selectedLayers).toEqual(['third'])
  })

  it('collapses a multi-selection back to a single layer on plain click', async () => {
    installLayerSelectionFixture()
    render(<Inspector />)
    await settle()

    fireEvent.click(screen.getByRole('button', { name: 'Edit Second' }), { ctrlKey: true })
    expect(useKoharuStore.getState().selectedLayers).toEqual(['element', 'second'])
    fireEvent.click(screen.getByRole('button', { name: 'Edit Hello' }))
    expect(useKoharuStore.getState().selectedLayers).toEqual(['element'])
  })

  it('resets a custom text frame to its automatic region', async () => {
    installProject()
    queryClient.setQueryData(pageKey, (page: { layers: Layer[] }) => ({
      ...page,
      layers: page.layers.map((layer) =>
        layer.type === 'text' ? { ...layer, automatic_region: 'bubble' } : layer,
      ),
    }))
    const reset = vi.spyOn(commands, 'resetText').mockResolvedValue(null)
    render(<Inspector />)

    expect(screen.getByText('Custom frame')).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Reset to auto fit' }))

    await waitFor(() => expect(reset).toHaveBeenCalledWith('element'))
  })

  it('starts the texture brush to fill text instead of opening a file', async () => {
    installProject()
    render(<Inspector />)
    await settle()

    fireEvent.click(screen.getByRole('button', { name: 'Text color' }))
    fireEvent.click(screen.getByRole('button', { name: 'Fill with texture' }))

    expect(useKoharuStore.getState().tool).toBe('texture_brush')
    expect(useKoharuStore.getState().textureTarget).toEqual({ layers: ['element'], stroke: false })
  })

  const bendText = (automaticRegion: string | null) =>
    queryClient.setQueryData(pageKey, (page: { layers: Layer[] }) => ({
      ...page,
      layers: page.layers.map((layer) =>
        layer.type === 'text'
          ? {
              ...layer,
              automatic_region: automaticRegion,
              typography: {
                auto_fit: true,
                warp: {
                  columns: 2,
                  rows: 2,
                  points: [
                    [0, -0.2],
                    [1, 0],
                    [0, 1],
                    [1, 1],
                  ],
                },
              },
            }
          : layer,
      ),
    }))

  it.each([
    [null, 'Reset changes'],
    ['bubble', 'Reset to auto fit'],
  ])('resets a bent text box (region %s) with one command', async (region, label) => {
    installProject()
    bendText(region)
    const reset = vi.spyOn(commands, 'resetText').mockResolvedValue(null)
    render(<Inspector />)

    fireEvent.click(screen.getByRole('button', { name: label }))

    await waitFor(() => expect(reset).toHaveBeenCalledWith('element'))
  })

  it.each([
    ['erased', { typography: { auto_fit: true, erased: true } }],
    ['rotated', { angle_degrees: 15 }],
  ])('offers Reset changes on a user box that was %s', async (_, change) => {
    installProject()
    queryClient.setQueryData(pageKey, (page: { layers: Layer[] }) => ({
      ...page,
      layers: page.layers.map((layer) =>
        layer.type === 'text' ? { ...layer, automatic_region: null, ...change } : layer,
      ),
    }))
    render(<Inspector />)
    await settle()

    expect(screen.getByRole('button', { name: 'Reset changes' })).toBeInTheDocument()
  })

  it('changes the pipeline scope and selected stages from the runtime selector', async () => {
    installProject()
    useKoharuStore.getState().selectPages(['page'])
    const run = vi.spyOn(commands, 'process').mockResolvedValue('job')
    render(<CanvasCommandBar />)

    fireEvent.click(screen.getByRole('button', { name: 'Processing settings' }))
    fireEvent.click(screen.getByRole('button', { name: /Scope Project/ }))
    fireEvent.click(screen.getByRole('button', { name: /Selected pages/ }))
    fireEvent.click(screen.getByRole('button', { name: /Stages 4 stages/ }))
    fireEvent.click(screen.getByRole('button', { name: /Translation/ }))
    fireEvent.click(screen.getByRole('button', { name: /Inpainting/ }))
    fireEvent.click(screen.getByRole('button', { name: 'Run processing' }))
    await waitFor(() =>
      expect(run).toHaveBeenLastCalledWith(
        { scope: 'pages', value: ['page'] },
        { operation: 'stages', stages: ['detection', 'ocr'] },
      ),
    )

    fireEvent.click(screen.getByRole('button', { name: 'Processing settings' }))
    fireEvent.click(screen.getByRole('button', { name: /Scope Selection/ }))
    fireEvent.click(screen.getByRole('button', { name: /Entire project/ }))
    fireEvent.click(screen.getByRole('button', { name: /Stages 2 stages/ }))
    fireEvent.click(screen.getByRole('button', { name: /Translation/ }))
    fireEvent.click(screen.getByRole('button', { name: /Inpainting/ }))
    fireEvent.click(screen.getByRole('button', { name: 'Run processing' }))
    await waitFor(() =>
      expect(run).toHaveBeenLastCalledWith({ scope: 'project' }, { operation: 'full' }),
    )
  })

  it('runs the entire project by default and exposes the runtime shortcuts', async () => {
    installProject()
    const run = vi.spyOn(commands, 'process').mockResolvedValue('job')
    render(<CanvasCommandBar />)

    fireEvent.click(screen.getByRole('button', { name: 'Run processing' }))
    await waitFor(() =>
      expect(run).toHaveBeenLastCalledWith({ scope: 'project' }, { operation: 'full' }),
    )

    const selector = screen.getByRole('button', { name: 'Processing settings' })
    const runButton = screen.getByRole('button', { name: 'Run processing' })
    expect(selector).toHaveClass('h-7')
    expect(runButton).toHaveClass('h-7', 'bg-primary/80', 'hover:bg-primary/90')
    fireEvent.click(selector)
    await waitFor(() => expect(commands.getTranslationModels).toHaveBeenCalled())
    expect(screen.getByRole('button', { name: /Model Gemma 4 E2B Instruct/ })).toBeInTheDocument()
    expect(screen.getByRole('button', { name: /Scope Project/ })).toBeInTheDocument()
    expect(screen.getByRole('button', { name: /Stages 4 stages/ })).toBeInTheDocument()
    expect(screen.getByRole('button', { name: /Instructions Not set/ })).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Settings' })).not.toBeInTheDocument()
  })

  it('configures translation instructions from the runtime selector', async () => {
    installProject()
    const user = userEvent.setup()
    const nextPreferences: Preferences = {
      ...preferences,
      pipeline: {
        ...preferences.pipeline,
        translation: {
          ...preferences.pipeline.translation,
          instructions: 'Keep character names unchanged.',
        },
      },
    }
    let finishSave!: (saved: Preferences) => void
    const pendingSave = new Promise<Preferences>((resolve) => {
      finishSave = resolve
    })
    const save = vi.spyOn(commands, 'savePreferences').mockImplementation(() => pendingSave)
    render(<CanvasCommandBar />)

    await user.click(screen.getByRole('button', { name: 'Processing settings' }))
    await waitFor(() => expect(commands.getTranslationModels).toHaveBeenCalled())
    await user.click(screen.getByRole('button', { name: /Instructions Not set/ }))
    expect(screen.queryByRole('combobox', { name: 'Target language' })).not.toBeInTheDocument()
    const instructions = screen.getByRole('textbox', { name: 'Translation instructions' })
    expect(instructions).toHaveClass('max-h-20', 'overflow-y-auto')
    await user.type(instructions, 'Keep character names unchanged.')
    expect(screen.queryByRole('button', { name: 'Apply output' })).not.toBeInTheDocument()

    await waitFor(() =>
      expect(save).toHaveBeenCalledWith(
        nextPreferences.pipeline,
        preferences.providers,
        preferences.typesetting,
        normalizeShortcuts(preferences.shortcuts),
      ),
    )
    expect(
      screen.queryByLabelText(/Saving output settings|outputPicker\.saving/),
    ).not.toBeInTheDocument()
    expect(instructions).not.toBeDisabled()
    expect(instructions).toHaveFocus()
    await act(async () => finishSave(nextPreferences))
    await waitFor(() =>
      expect(useKoharuStore.getState().preferences?.pipeline.translation).toEqual(
        nextPreferences.pipeline.translation,
      ),
    )
    expect(instructions).toBeInTheDocument()
    expect(instructions).toHaveFocus()
  })

  it('preserves the runtime shortcuts while visiting settings', async () => {
    installProject()
    const user = userEvent.setup()
    const save = vi
      .spyOn(commands, 'savePreferences')
      .mockImplementation(async (pipeline, providers, typesetting, _shortcuts) => ({
        ...preferences,
        pipeline,
        providers,
        typesetting,
      }))
    render(<SettingsNavigationHarness />)

    await user.click(screen.getByRole('button', { name: 'Processing settings' }))
    await user.click(screen.getByRole('button', { name: /Scope Project/ }))
    await user.click(screen.getByRole('button', { name: /Current page/ }))
    await user.click(screen.getByRole('button', { name: /Stages 4 stages/ }))
    await user.click(screen.getByRole('button', { name: /Translation/ }))
    await user.click(screen.getByRole('button', { name: /Inpainting/ }))
    await user.click(screen.getByRole('button', { name: 'Back' }))
    await user.click(screen.getByRole('button', { name: /Instructions Not set/ }))
    await user.type(
      screen.getByRole('textbox', { name: 'Translation instructions' }),
      'Keep names.',
    )

    act(() => useKoharuStore.getState().setSettingsOpen(true))
    await waitFor(() => expect(save).toHaveBeenCalled())
    await user.click(screen.getByRole('button', { name: 'Back to editor' }))
    await user.click(screen.getByRole('button', { name: 'Processing settings' }))

    expect(screen.getByRole('button', { name: /Scope Page/ })).toBeInTheDocument()
    expect(screen.getByRole('button', { name: /Stages 2 stages/ })).toBeInTheDocument()
    expect(screen.getByRole('button', { name: /Instructions Keep names\./ })).toBeInTheDocument()
  })

  it('changes the translation model without re-enabling vision or reasoning', async () => {
    installProject()
    const user = userEvent.setup()
    const currentPreferences: Preferences = {
      ...preferences,
      pipeline: {
        ...preferences.pipeline,
        translation: {
          ...preferences.pipeline.translation,
          generation: {
            ...preferences.pipeline.translation.generation,
            vision: false,
            reasoning: false,
          },
        },
      },
    }
    useKoharuStore.setState({ preferences: currentPreferences })
    const nextPreferences: Preferences = {
      ...currentPreferences,
      pipeline: {
        ...currentPreferences.pipeline,
        translation: {
          ...currentPreferences.pipeline.translation,
          model: {
            provider: 'openai-compatible',
            model: 'gemma4-12b-it',
            vision: true,
            reasoning: true,
          },
        },
      },
    }
    const save = vi.spyOn(commands, 'savePreferences').mockResolvedValue(nextPreferences)
    useKoharuStore.setState({
      translationModels: [
        ...useKoharuStore.getState().translationModels,
        {
          provider: 'openai-compatible',
          model: 'gemma4-12b-it',
          name: 'Gemma 4 12B',
          vision: true,
          reasoning: true,
        },
      ],
    })
    render(<CanvasCommandBar />)

    fireEvent.click(screen.getByRole('button', { name: 'Processing settings' }))
    fireEvent.click(screen.getByRole('button', { name: /Model Gemma 4 E2B Instruct/ }))
    const search = screen.getByRole('textbox', { name: 'Search models' })
    expect(search).toHaveFocus()
    await user.type(search, '12b')
    expect(
      screen.queryByRole('button', { name: 'Use Gemma 4 E2B Instruct from OpenAI-compatible' }),
    ).not.toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Use Gemma 4 12B from OpenAI-compatible' }))

    await waitFor(() =>
      expect(save).toHaveBeenCalledWith(
        nextPreferences.pipeline,
        currentPreferences.providers,
        currentPreferences.typesetting,
        normalizeShortcuts(preferences.shortcuts),
      ),
    )
    expect(useKoharuStore.getState().preferences?.pipeline.translation).toEqual(
      nextPreferences.pipeline.translation,
    )
  })

  it('preserves vision when the runtime selector chooses a text-only model', async () => {
    installProject()
    const nextPreferences: Preferences = {
      ...preferences,
      pipeline: {
        ...preferences.pipeline,
        translation: {
          ...preferences.pipeline.translation,
          model: {
            provider: 'openai-compatible',
            model: 'local-chat',
            vision: false,
            reasoning: true,
          },
          generation: {
            ...preferences.pipeline.translation.generation,
            vision: true,
            reasoning: false,
          },
        },
      },
    }
    const save = vi.spyOn(commands, 'savePreferences').mockResolvedValue(nextPreferences)
    useKoharuStore.setState({
      translationModels: [
        ...useKoharuStore.getState().translationModels,
        {
          provider: 'openai-compatible',
          model: 'local-chat',
          name: 'Local Chat',
          vision: false,
          reasoning: true,
        },
      ],
    })
    render(<CanvasCommandBar />)

    fireEvent.click(screen.getByRole('button', { name: 'Processing settings' }))
    fireEvent.click(screen.getByRole('button', { name: /Model Gemma 4 E2B Instruct/ }))
    fireEvent.click(screen.getByRole('button', { name: 'Use Local Chat from OpenAI-compatible' }))

    await waitFor(() =>
      expect(save).toHaveBeenCalledWith(
        nextPreferences.pipeline,
        preferences.providers,
        preferences.typesetting,
        normalizeShortcuts(preferences.shortcuts),
      ),
    )
    expect(useKoharuStore.getState().preferences?.pipeline.translation).toEqual(
      nextPreferences.pipeline.translation,
    )
  })

  it('wraps long model names inside the runtime selector', async () => {
    installProject()
    const longName = 'Llama 3.2 8x3b Moe Dark Champion Instruct Uncensored Abliterated 18.4b'
    useKoharuStore.setState({
      translationModels: [
        ...useKoharuStore.getState().translationModels,
        {
          provider: 'openai-compatible',
          model: 'long-model',
          name: longName,
          vision: true,
          reasoning: false,
        },
      ],
    })
    render(<CanvasCommandBar />)

    fireEvent.click(screen.getByRole('button', { name: 'Processing settings' }))
    fireEvent.click(screen.getByRole('button', { name: /Model Gemma 4 E2B Instruct/ }))

    const label = await screen.findByText(longName)
    await waitFor(() => expect(commands.getTranslationModels).toHaveBeenCalled())
    expect(label).toHaveClass('wrap-anywhere')
    expect(label.parentElement).toHaveClass('overflow-hidden')
    expect(label.closest('button')).toHaveClass('max-w-full', 'min-w-0', 'overflow-hidden')
    const content = label.closest('[data-slot="scroll-area-content"]')
    expect(content).toHaveStyle({ width: '100%' })
    expect(content?.closest('[data-slot="scroll-area-viewport"]')).toHaveClass('h-auto', 'max-h-64')
  })

  it('edits and persists pipeline and translation preferences from the settings page', async () => {
    installProject()
    const user = userEvent.setup()
    useKoharuStore.setState({ settingsOpen: true })
    const save = vi.spyOn(commands, 'savePreferences').mockResolvedValue(preferences)
    render(<SettingsPage />)

    expect(screen.queryByRole('button', { name: 'Appearance' })).not.toBeInTheDocument()
    expect(screen.getByRole('heading', { level: 2, name: 'Pipeline' })).toBeInTheDocument()
    expect(screen.getAllByRole('combobox')).toHaveLength(3)
    fireEvent.change(screen.getByRole('spinbutton', { name: 'Text threshold' }), {
      target: { value: '0.42' },
    })
    await waitFor(() =>
      expect(save).toHaveBeenCalledWith(
        expect.objectContaining({
          processor: expect.objectContaining({
            'koharu-layout-3': expect.objectContaining({ text_threshold: 0.42 }),
          }),
        }),
        preferences.providers,
        preferences.typesetting,
        normalizeShortcuts(preferences.shortcuts),
      ),
    )
    expect(screen.getByLabelText('OpenAI-compatible API key')).toBeInTheDocument()
    expect(screen.getAllByLabelText('Base URL')).toHaveLength(1)
    expect(screen.queryByRole('tab', { name: 'Providers' })).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Providers' })).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Translation' })).not.toBeInTheDocument()
    expect(screen.queryByText('Temperature')).not.toBeInTheDocument()
    expect(screen.getByText('Choose the model used to translate text.')).toBeInTheDocument()
    expect(screen.getByText('Use model reasoning during translation.')).toBeInTheDocument()
    const reasoning = screen.getByRole('switch', { name: 'Enable reasoning' })
    expect(reasoning).not.toHaveAttribute('aria-disabled', 'true')
    expect(screen.queryByText('Enable reasoning')).not.toBeInTheDocument()
    save.mockClear()
    await user.click(reasoning)
    await waitFor(() =>
      expect(save).toHaveBeenCalledWith(
        expect.objectContaining({
          translation: expect.objectContaining({
            generation: expect.objectContaining({ reasoning: true }),
          }),
        }),
        preferences.providers,
        preferences.typesetting,
        normalizeShortcuts(preferences.shortcuts),
      ),
    )
    const vision = screen.getByRole('switch', { name: 'Vision' })
    expect(screen.getByText('Feed page images to the LLM during translation.')).toBeInTheDocument()
    expect(vision).toBeChecked()
    save.mockClear()
    await user.click(vision)
    await waitFor(() =>
      expect(save).toHaveBeenCalledWith(
        expect.objectContaining({
          translation: expect.objectContaining({
            generation: expect.objectContaining({ vision: false }),
          }),
        }),
        preferences.providers,
        preferences.typesetting,
        normalizeShortcuts(preferences.shortcuts),
      ),
    )
    expect(screen.getByLabelText('Translation model')).toHaveTextContent('Gemma 4 E2B Instruct')
    await user.click(screen.getByLabelText('Translation model'))
    const modelSearch = screen.getByRole('textbox', { name: 'Search models' })
    expect(modelSearch).toHaveFocus()
    await user.type(modelSearch, 'missing model')
    expect(screen.getByText('No models match this search.')).toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: 'Clear search' }))
    expect(
      screen.getByRole('button', { name: 'Use Gemma 4 E2B Instruct from OpenAI-compatible' }),
    ).toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: 'Back' }))
    expect(screen.queryByLabelText('Target language')).not.toBeInTheDocument()
    expect(screen.getByLabelText('Translation instructions')).toHaveClass(
      'field-sizing-fixed',
      'overflow-y-auto',
    )
  })

  it('leaves a base URL as typed while the field has focus', async () => {
    installProject()
    useKoharuStore.setState({ settingsOpen: true })
    // The saved URL comes back normalized, as `Url` writes an IPv4 host out in full.
    const save = vi
      .spyOn(commands, 'savePreferences')
      .mockImplementation(async (pipeline, providers, typesetting, shortcuts) => ({
        pipeline,
        providers: {
          entries: providers.entries.map((entry) => ({
            ...entry,
            config: {
              ...entry.config,
              settings: { base_url: new URL(entry.config.settings.base_url!).href },
            },
          })),
        },
        typesetting,
        shortcuts,
      }))
    render(<SettingsPage />)
    const field = screen.getByLabelText('Base URL')

    fireEvent.change(field, { target: { value: 'http://192.168' } })
    await waitFor(() =>
      expect(useKoharuStore.getState().preferences?.providers.entries[0]?.config.settings).toEqual({
        base_url: 'http://192.0.0.168/',
      }),
    )
    await settle()
    expect(field).toHaveValue('http://192.168')
    fireEvent.blur(field)
    expect(field).toHaveValue('http://192.0.0.168/')

    // Half a URL is not saved: it would only fail.
    save.mockClear()
    fireEvent.change(field, { target: { value: 'http:' } })
    await new Promise((resolve) => setTimeout(resolve, 400))
    expect(field).toHaveValue('http:')
    expect(save).not.toHaveBeenCalled()
  })

  it('keeps generation controls independent from model capabilities', async () => {
    installProject()
    const user = userEvent.setup()
    const configured: Preferences = {
      ...preferences,
      pipeline: {
        ...preferences.pipeline,
        translation: {
          ...preferences.pipeline.translation,
          model: {
            provider: 'openai-compatible',
            model: 'local-chat',
            vision: false,
            reasoning: true,
          },
          generation: {
            ...preferences.pipeline.translation.generation,
            reasoning: false,
          },
        },
      },
    }
    useKoharuStore.setState({
      settingsOpen: true,
      preferences: configured,
      translationModels: [
        {
          provider: 'openai-compatible',
          model: 'local-chat',
          name: 'Local Chat',
          vision: false,
          reasoning: true,
        },
      ],
    })
    const save = vi.spyOn(commands, 'savePreferences').mockResolvedValue(configured)
    render(<SettingsPage />)

    fireEvent.click(screen.getByRole('button', { name: 'Pipeline' }))
    const reasoning = screen.getByRole('switch', { name: 'Enable reasoning' })
    expect(reasoning).not.toHaveAttribute('aria-disabled', 'true')
    expect(screen.getByRole('switch', { name: 'Vision' })).not.toHaveAttribute(
      'aria-disabled',
      'true',
    )
    await user.click(reasoning)
    await waitFor(() =>
      expect(save).toHaveBeenCalledWith(
        expect.objectContaining({
          translation: expect.objectContaining({
            generation: expect.objectContaining({ reasoning: true }),
          }),
        }),
        configured.providers,
        configured.typesetting,
        normalizeShortcuts(preferences.shortcuts),
      ),
    )
  })

  it('keeps a configured API key private and allows clearing it', async () => {
    const user = userEvent.setup()
    const onChange = vi.fn()
    const providers = {
      entries: [
        {
          name: 'OpenAI-compatible',
          config: { provider: 'openai-compatible' as const, settings: { base_url: null } },
          credential: { configured: true, value: null, clear: false },
        },
      ],
    }
    render(
      <TranslationSection
        translation={preferences.pipeline.translation}
        onTranslationChange={vi.fn()}
        providers={providers}
        onProvidersChange={onChange}
        modelChoices={[]}
      />,
    )

    const input = screen.getByLabelText('OpenAI-compatible API key')
    expect(screen.getByText('API key')).toHaveAttribute('for', input.id)
    expect(input).toHaveAttribute('type', 'text')
    expect(input).toHaveAttribute('autocomplete', 'off')
    expect(input).toHaveAttribute('autocapitalize', 'none')
    expect(input).toHaveAttribute('spellcheck', 'false')
    expect(input).toHaveClass(
      '[-webkit-text-security:disc]',
      '[&::placeholder]:[-webkit-text-security:none]',
    )
    expect(input).toHaveValue('')
    expect(input).toHaveAttribute('placeholder', 'Configured')
    expect(
      screen.queryByRole('button', { name: 'Reveal OpenAI-compatible API key' }),
    ).not.toBeInTheDocument()

    const clear = screen.getByRole('button', { name: 'Clear OpenAI-compatible API key' })
    expect(clear.querySelector('.lucide-eraser')).toBeInTheDocument()
    expect(clear).not.toHaveClass('text-destructive')
    await user.click(clear)
    expect(onChange).toHaveBeenCalledWith({
      entries: [
        expect.objectContaining({
          credential: { configured: false, value: null, clear: true },
        }),
      ],
    })
  })

  it('preserves a credential draft and focus when autosave finishes', async () => {
    installProject()
    const user = userEvent.setup()
    useKoharuStore.setState({ settingsOpen: true })
    const save = vi
      .spyOn(commands, 'savePreferences')
      .mockImplementation(async (pipeline, providers, typesetting, _shortcuts) => ({
        ...preferences,
        pipeline,
        providers: {
          entries: providers.entries.map((entry) => ({
            ...entry,
            credential: entry.credential?.value
              ? { configured: true, value: null, clear: false }
              : entry.credential,
          })),
        },
        typesetting,
      }))
    render(<SettingsPage />)

    await user.click(screen.getByRole('button', { name: 'Pipeline' }))
    const input = screen.getByLabelText('OpenAI-compatible API key')
    await user.type(input, 's')
    await waitFor(() => expect(save).toHaveBeenCalled())

    await waitFor(() => {
      expect(screen.getByLabelText('OpenAI-compatible API key')).toBe(input)
      expect(input).toHaveFocus()
      expect(input).toHaveValue('s')
    })
  })

  it('clamps a threshold typed past its bounds before saving it', async () => {
    installProject()
    useKoharuStore.setState({ settingsOpen: true })
    const save = vi.spyOn(commands, 'savePreferences').mockResolvedValue(preferences)
    render(<SettingsPage />)

    fireEvent.click(screen.getByRole('button', { name: 'Pipeline' }))
    fireEvent.change(screen.getByRole('spinbutton', { name: 'Text threshold' }), {
      target: { value: '15' },
    })
    await waitFor(() =>
      expect(save).toHaveBeenCalledWith(
        expect.objectContaining({
          processor: expect.objectContaining({
            'koharu-layout-3': expect.objectContaining({ text_threshold: 1 }),
          }),
        }),
        preferences.providers,
        preferences.typesetting,
        normalizeShortcuts(preferences.shortcuts),
      ),
    )
  })

  it('shows every detector option and saves them', async () => {
    installProject()
    useKoharuStore.setState({ settingsOpen: true })
    const save = vi.spyOn(commands, 'savePreferences').mockResolvedValue(preferences)
    render(<SettingsPage />)

    fireEvent.click(screen.getByRole('button', { name: 'Pipeline' }))
    for (const name of ['Text threshold', 'Onomatopoeia threshold', 'Pixels']) {
      expect(screen.getByRole('spinbutton', { name })).toBeVisible()
    }
    fireEvent.click(screen.getByRole('switch', { name: 'Onomatopoeia' }))
    fireEvent.change(screen.getByRole('spinbutton', { name: 'Pixels' }), {
      target: { value: '4' },
    })
    await waitFor(() =>
      expect(save).toHaveBeenLastCalledWith(
        expect.objectContaining({
          processor: expect.objectContaining({
            'koharu-layout-3': expect.objectContaining({ onomatopoeia: true, dilation: 4 }),
          }),
        }),
        preferences.providers,
        preferences.typesetting,
        normalizeShortcuts(preferences.shortcuts),
      ),
    )
  })

  it('shows how many megabytes of a download have arrived', () => {
    useKoharuStore.setState({
      downloads: {
        '1': {
          id: 1,
          state: 'running',
          name: 'torch.tar.gz',
          completed: 12_340_000,
          total: 50_000_000,
          error: null,
        },
      },
    })
    render(<ActivityCenter />)

    expect(screen.getByText('12.3 MB of 50.0 MB')).toBeInTheDocument()
    expect(screen.getByText('24%')).toBeInTheDocument()
  })

  it('saves a newer model selection after an in-flight provider save', async () => {
    installProject()
    const user = userEvent.setup()
    const configured: Preferences = { ...preferences }
    useKoharuStore.setState({
      settingsOpen: true,
      preferences: configured,
      translationModels: [
        ...useKoharuStore.getState().translationModels,
        {
          provider: 'openai-compatible',
          model: 'late-model',
          name: 'Late Model',
          vision: true,
          reasoning: true,
        },
      ],
    })
    let resolveFirst: ((value: Preferences) => void) | undefined
    const first = new Promise<Preferences>((resolve) => {
      resolveFirst = resolve
    })
    let firstResult: Preferences | undefined
    let invocation = 0
    const save = vi
      .spyOn(commands, 'savePreferences')
      .mockImplementation(async (pipeline, providers, typesetting, shortcuts) => {
        const saved = { ...configured, pipeline, providers, typesetting, shortcuts }
        if (invocation++ === 0) {
          firstResult = saved
          return first
        }
        return saved
      })
    render(<SettingsPage />)

    await user.click(screen.getByRole('button', { name: 'Pipeline' }))
    await user.type(screen.getByLabelText('OpenAI-compatible API key'), 'secret')
    await waitFor(() => expect(save).toHaveBeenCalledTimes(1))
    await user.click(screen.getByLabelText('Translation model'))
    await user.click(screen.getByRole('button', { name: 'Use Late Model from OpenAI-compatible' }))
    await user.click(screen.getByRole('button', { name: 'Back to editor' }))

    expect(save).toHaveBeenCalledTimes(1)
    await act(async () => {
      resolveFirst?.(firstResult!)
      await first
    })
    await waitFor(() => expect(save).toHaveBeenCalledTimes(2))
    await waitFor(() => {
      expect(useKoharuStore.getState().settingsOpen).toBe(false)
      expect(useKoharuStore.getState().preferences?.pipeline.translation.model).toMatchObject({
        provider: 'openai-compatible',
        model: 'late-model',
      })
    })
  })

  it('adds and removes default font families from typesetting settings', async () => {
    installProject()
    const user = userEvent.setup()
    useKoharuStore.setState({ settingsOpen: true })
    queryClient.setQueryData(fontsKey, [
      {
        name: 'Noto Sans',
        metadata: {
          primary_script: 'latn',
          scripts: ['latn'],
          languages: ['en'],
          category: 'SANS_SERIF',
          classifications: ['sans-serif'],
          use_cases: ['body-text'],
        },
        sources: ['system'],
        faces: [
          {
            postscript_name: 'NotoSans-Regular',
            weight: 400,
            weight_range: null,
            style: 'normal',
          },
        ],
      },
      {
        name: 'Arial',
        metadata: {
          primary_script: 'latn',
          scripts: ['latn'],
          languages: ['en'],
          category: 'SANS_SERIF',
          classifications: ['sans-serif'],
          use_cases: ['body-text'],
        },
        sources: ['system'],
        faces: [
          {
            postscript_name: 'ArialMT',
            weight: 400,
            weight_range: null,
            style: 'normal',
          },
        ],
      },
    ])
    const save = vi
      .spyOn(commands, 'savePreferences')
      .mockImplementation(async (pipeline, providers, typesetting, _shortcuts) => ({
        ...preferences,
        pipeline,
        providers,
        typesetting,
      }))
    render(<SettingsPage />)

    await user.click(screen.getByRole('button', { name: 'Typesetting' }))
    expect(screen.getByRole('heading', { level: 2, name: 'Typesetting' })).toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: 'Add font family' }))
    await user.click(await screen.findByRole('option', { name: 'Arial, System' }))

    await waitFor(() =>
      expect(save).toHaveBeenLastCalledWith(
        preferences.pipeline,
        preferences.providers,
        {
          font_families: ['Noto Sans', 'Arial'],
        },
        normalizeShortcuts(preferences.shortcuts),
      ),
    )
    await user.click(screen.getByRole('button', { name: 'Remove Noto Sans' }))
    await waitFor(() =>
      expect(save).toHaveBeenLastCalledWith(
        preferences.pipeline,
        preferences.providers,
        {
          font_families: ['Arial'],
        },
        normalizeShortcuts(preferences.shortcuts),
      ),
    )
  })

  it('tracks arbitrary concurrent commands until each one settles', async () => {
    const first = Promise.withResolvers<string>()
    const second = Promise.withResolvers<string>()
    const command = vi
      .fn<(name: string, count: number) => Promise<string>>()
      .mockReturnValueOnce(first.promise)
      .mockReturnValueOnce(second.promise)
    const { result } = renderHook(
      () => useCommand(['rebuild-index'], command, 'Rebuilding index…'),
      {
        wrapper: ({ children }) => (
          <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
        ),
      },
    )
    render(<ActivityCenter />)

    act(() => {
      result.current.run('first', 2)
      result.current.run('second', 3)
    })
    await waitFor(() => expect(screen.getAllByRole('status')).toHaveLength(2))
    expect(screen.getAllByText('Rebuilding index…')).toHaveLength(2)
    expect(command).toHaveBeenNthCalledWith(1, 'first', 2)
    expect(command).toHaveBeenNthCalledWith(2, 'second', 3)
    expect(result.current.busy).toBe(true)

    await act(async () => first.resolve('done'))
    await waitFor(() => expect(screen.getAllByRole('status')).toHaveLength(1))
    expect(result.current.busy).toBe(true)

    await act(async () => second.reject(new Error('Index failed')))
    await waitFor(() => expect(screen.queryByRole('status')).not.toBeInTheDocument())
    expect(result.current.busy).toBe(false)
    expect(screen.queryByRole('complementary', { name: 'Activity' })).not.toBeInTheDocument()
  })

  it('keeps running work visible and stoppable', async () => {
    installProject()
    useKoharuStore.setState({
      jobs: {
        job: {
          state: 'running',
          id: 'job',
          completed: 1,
          total: 4,
          page: 'page',
          stage: 'ocr',
          model: 'manga-ocr-charspot',
          error: null,
          failures: [],
        },
      },
    })
    // A real page label is a filename, which says nothing about position in
    // the run, so the row numbers it too.
    queryClient.setQueryData(pagesKey, [
      {
        id: 'page',
        label: 'cover.png',
        size: { width: 1000, height: 1500 },
        source_asset: 'source',
        layer_count: 1,
      },
    ])
    const stop = vi.spyOn(commands, 'stopJob').mockResolvedValue(null)
    render(<ActivityCenter />)
    expect(screen.getByText('25%')).toBeInTheDocument()
    // Separate elements, so a long label truncates without taking the model.
    expect(screen.getByText('Page 1: cover.png')).toBeInTheDocument()
    expect(screen.getByText('manga-ocr-charspot')).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Stop' }))
    await waitFor(() => expect(stop).toHaveBeenCalledWith('job'))
  })

  it('says which pages a finished run went past, and why', () => {
    installProject()
    useKoharuStore.setState({
      jobs: {
        job: {
          state: 'finished',
          id: 'job',
          completed: 1,
          total: 1,
          page: 'page',
          stage: 'translation',
          model: null,
          error: null,
          failures: [{ page: 'page', stage: 'translation', error: 'the server is away' }],
        },
      },
    })
    render(<ActivityCenter />)
    expect(screen.getByText('Translation failed on 1 page')).toBeInTheDocument()
    expect(screen.getByText('the server is away')).toBeInTheDocument()
    expect(screen.getByText('Page 1: Page 1')).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Dismiss' }))
    expect(screen.queryByRole('complementary', { name: 'Activity' })).not.toBeInTheDocument()
  })

  it('combines concurrent downloads into one progress bar', () => {
    useKoharuStore.setState({
      downloads: {
        one: {
          id: 1,
          state: 'running',
          name: 'one.ttf',
          completed: 25,
          total: 100,
          error: null,
        },
        two: {
          id: 2,
          state: 'running',
          name: 'two.ttf',
          completed: 75,
          total: 100,
          error: null,
        },
      },
    })

    render(<ActivityCenter />)

    expect(screen.getByText('Downloading 2 files')).toBeInTheDocument()
    expect(screen.getByText('50%')).toBeInTheDocument()
    expect(screen.getAllByRole('progressbar')).toHaveLength(1)
    expect(screen.queryByText('one.ttf')).not.toBeInTheDocument()
    expect(screen.queryByText('two.ttf')).not.toBeInTheDocument()
  })
})
