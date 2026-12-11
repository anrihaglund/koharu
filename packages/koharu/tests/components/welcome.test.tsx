import { QueryClientProvider } from '@tanstack/react-query'
import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { StartView } from '@/components/start/StartView'
import { queryClient, useProject } from '@/lib/queries'
import { commands } from '@koharu/bridge/protocol'

function ProjectFlow() {
  const project = useProject().data
  return project ? <p>Opened {project.name}</p> : <StartView />
}

function renderProjectFlow() {
  return render(
    <QueryClientProvider client={queryClient}>
      <ProjectFlow />
    </QueryClientProvider>,
  )
}

describe('StartView', () => {
  afterEach(() => vi.restoreAllMocks())

  it('creates a managed project by name', async () => {
    let opened = false
    vi.spyOn(commands, 'getProject').mockImplementation(async () =>
      opened
        ? {
            name: 'Volume 1',
            revision: 0,
            active_page: null,
            can_undo: false,
            can_redo: false,
          }
        : null,
    )
    vi.spyOn(commands, 'listProjects').mockResolvedValue([])
    const create = vi.spyOn(commands, 'createProject').mockImplementation(async () => {
      opened = true
      return null
    })
    renderProjectFlow()
    expect(await screen.findByRole('heading', { name: 'Projects' })).toBeInTheDocument()
    fireEvent.change(screen.getByRole('textbox', { name: 'Project name' }), {
      target: { value: 'Volume 1' },
    })
    const createButton = screen.getByRole('button', { name: 'Create' })
    await waitFor(() => expect(createButton).toBeEnabled())
    fireEvent.click(createButton)
    await waitFor(() => expect(create).toHaveBeenCalledWith('Volume 1'))
    expect(await screen.findByText('Opened Volume 1')).toBeInTheDocument()
  })

  it('opens a managed project without reloading the application', async () => {
    let opened = false
    vi.spyOn(commands, 'getProject').mockImplementation(async () =>
      opened
        ? {
            name: 'Blue Archive',
            revision: 1,
            active_page: null,
            can_undo: false,
            can_redo: false,
          }
        : null,
    )
    vi.spyOn(commands, 'listProjects').mockResolvedValue([{ name: 'Blue Archive' }])
    const open = vi.spyOn(commands, 'openProject').mockImplementation(async () => {
      opened = true
      return null
    })
    renderProjectFlow()

    const project = (await screen.findByText('Blue Archive')).closest('button')
    if (!project) throw new Error('project row is not interactive')
    await waitFor(() => expect(project).toBeEnabled())
    fireEvent.click(project)

    await waitFor(() => expect(open).toHaveBeenCalledWith('Blue Archive'))
    expect(await screen.findByText('Opened Blue Archive')).toBeInTheDocument()
  })

  it('confirms before deleting a managed project', async () => {
    vi.spyOn(commands, 'listProjects')
      .mockResolvedValueOnce([{ name: 'Blue Archive' }])
      .mockResolvedValueOnce([])
    const remove = vi.spyOn(commands, 'deleteProject').mockResolvedValue(null)
    render(<StartView />)

    const deleteButton = await screen.findByRole('button', { name: 'Delete Blue Archive' })
    await waitFor(() => expect(deleteButton).toBeEnabled())
    fireEvent.click(deleteButton)

    expect(screen.getByRole('alertdialog')).toHaveTextContent(
      'This permanently deletes “Blue Archive” and all of its pages.',
    )
    expect(remove).not.toHaveBeenCalled()

    fireEvent.click(screen.getByRole('button', { name: 'Delete project' }))
    await waitFor(() => expect(remove).toHaveBeenCalledWith('Blue Archive'))
  })

  it('renames a project inline', async () => {
    vi.spyOn(commands, 'listProjects')
      .mockResolvedValueOnce([{ name: 'Blue Archive' }])
      .mockResolvedValueOnce([{ name: 'Volume 2' }])
    const rename = vi.spyOn(commands, 'renameProject').mockResolvedValue(null)
    render(<StartView />)

    const button = await screen.findByRole('button', { name: 'Rename Blue Archive' })
    await waitFor(() => expect(button).toBeEnabled())
    fireEvent.click(button)

    const input = await screen.findByRole('textbox', { name: 'Rename Blue Archive' })
    fireEvent.change(input, { target: { value: 'Volume 2' } })
    fireEvent.keyDown(input, { key: 'Enter' })

    await waitFor(() => expect(rename).toHaveBeenCalledWith('Blue Archive', 'Volume 2'))
    expect(await screen.findByText('Volume 2')).toBeInTheDocument()
  })

  it('keeps project shortcuts hidden unless the row is hovered, even while disabled', async () => {
    vi.spyOn(commands, 'listProjects').mockResolvedValue([{ name: 'Blue Archive' }])
    render(<StartView />)

    for (const name of ['Rename', 'Copy', 'Delete']) {
      const button = await screen.findByRole('button', { name: `${name} Blue Archive` })
      // The Button base style dims disabled buttons to 50%, which used to
      // override opacity-0 for every row while a project was opening.
      expect(button).toHaveClass(
        'opacity-0',
        'disabled:opacity-0',
        'group-hover:disabled:opacity-50',
      )
      expect(button).not.toHaveClass('disabled:opacity-50')
    }
  })

  it('copies a project', async () => {
    vi.spyOn(commands, 'listProjects')
      .mockResolvedValueOnce([{ name: 'Blue Archive' }])
      .mockResolvedValueOnce([{ name: 'Blue Archive' }, { name: 'Blue Archive copy' }])
    const duplicate = vi.spyOn(commands, 'duplicateProject').mockResolvedValue('Blue Archive copy')
    render(<StartView />)

    const button = await screen.findByRole('button', { name: 'Copy Blue Archive' })
    await waitFor(() => expect(button).toBeEnabled())
    fireEvent.click(button)

    await waitFor(() => expect(duplicate).toHaveBeenCalledWith('Blue Archive'))
    expect(await screen.findByText('Blue Archive copy')).toBeInTheDocument()
  })
})
