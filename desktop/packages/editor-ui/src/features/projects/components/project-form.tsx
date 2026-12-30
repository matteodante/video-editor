import { useState, useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import { useForm } from 'react-hook-form'
import { zodResolver } from '@hookform/resolvers/zod'
import { Button } from '@/components/ui/button'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import type { Project } from '@/types/project'
import { Link } from '@tanstack/react-router'
import {
  createProjectFormSchema,
  type ProjectFormData,
  type ProjectTemplate,
  DEFAULT_PROJECT_VALUES,
  PROJECT_TEMPLATES,
} from '../utils/validation'
import { getProjectFpsOptions, projectFpsValue, projectRetime } from '../utils/project-fps'
import { ProjectTemplatePicker } from './project-template-picker'

interface ProjectFormProps {
  onSubmit: (data: ProjectFormData) => Promise<void> | void
  onCancel?: () => void
  project?: Project
  isSubmitting: boolean
}

export function ProjectForm({ onSubmit, onCancel, project, isSubmitting }: ProjectFormProps) {
  const { t, i18n } = useTranslation()
  const defaultValues = project
    ? {
        name: project.name,
        description: project.description,
        width: project.metadata.width,
        height: project.metadata.height,
        fps: project.metadata.fps,
      }
    : DEFAULT_PROJECT_VALUES
  const validationSchema = useMemo(() => createProjectFormSchema((key) => t(key)), [t])

  const {
    register,
    handleSubmit,
    formState: { errors, isValid },
    watch,
    setValue,
  } = useForm<ProjectFormData>({
    resolver: zodResolver(validationSchema),
    defaultValues,
    mode: 'onChange',
  })

  const [selectedTemplateId, setSelectedTemplateId] = useState(() =>
    PROJECT_TEMPLATES.find(
      (template) => template.width === defaultValues.width && template.height === defaultValues.height,
    )?.id ?? 'custom',
  )
  const [confirmed, setConfirmed] = useState(false)
  const fps = watch('fps')
  const fpsOptions = getProjectFpsOptions(defaultValues.fps)
  const selectedFpsValue = projectFpsValue(fps)
  const retime = useMemo(() => project && projectRetime(project, fps), [project, fps])
  const needsConfirmation = Boolean(retime) && !confirmed

  const handleSelectTemplate = (template: ProjectTemplate) => {
    setSelectedTemplateId(template.id)
    setValue('width', template.width, { shouldValidate: true })
    setValue('height', template.height, { shouldValidate: true })
  }

  return (
    <form
      onSubmit={handleSubmit((data) => {
        if (!needsConfirmation) return onSubmit(data)
      })}
      className="flex min-h-0 flex-col gap-4"
    >
      <div className="grid min-h-0 grid-cols-1 items-start gap-5 overflow-y-auto lg:grid-cols-[minmax(320px,420px)_1fr]">
        <div className="panel-bg border border-border rounded-lg p-5">
          <div className="flex items-center gap-3 mb-4">
            <div className="h-8 w-1 bg-primary rounded-full" />
            <h2 className="text-lg font-medium text-foreground">
              {t('projects.form.projectDetails')}
            </h2>
          </div>

          <div className="space-y-4">
            {/* Project Name */}
            <div>
              <label htmlFor="name" className="block text-sm font-medium text-foreground mb-2">
                {t('projects.form.projectName')} <span className="text-destructive">*</span>
              </label>
              <input
                id="name"
                type="text"
                {...register('name')}
                className="w-full px-3 py-2 bg-secondary border border-input rounded-md text-foreground placeholder:text-muted-foreground focus:outline-none focus:ring-2 focus:ring-ring focus:border-transparent transition-[color,border-color,box-shadow] duration-150"
                placeholder={t('projects.form.projectNamePlaceholder')}
              />
              {errors.name && (
                <p className="mt-1.5 text-sm text-destructive">{errors.name.message}</p>
              )}
            </div>

            {/* Description */}
            <div>
              <label
                htmlFor="description"
                className="block text-sm font-medium text-foreground mb-2"
              >
                {t('projects.form.description')}
              </label>
              <textarea
                id="description"
                rows={4}
                {...register('description')}
                className="w-full px-3 py-2 bg-secondary border border-input rounded-md text-foreground placeholder:text-muted-foreground focus:outline-none focus:ring-2 focus:ring-ring focus:border-transparent transition-[color,border-color,box-shadow] duration-150 resize-none"
                placeholder={t('projects.form.descriptionPlaceholder')}
              />
              {errors.description && (
                <p className="mt-1.5 text-sm text-destructive">{errors.description.message}</p>
              )}
            </div>

            {/* Frame Rate */}
            <div>
              <label htmlFor="fps" className="block text-sm font-medium text-foreground mb-2">
                {t('projects.form.frameRate')}
              </label>
              <Select
                value={selectedFpsValue.toString()}
                onValueChange={(value) => {
                  setConfirmed(false)
                  setValue('fps', Number(value), { shouldValidate: true })
                }}
              >
                <SelectTrigger id="fps">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {fpsOptions.map((preset) => (
                    <SelectItem key={preset.value} value={preset.value.toString()}>
                      {preset.label}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              {errors.fps && (
                <p className="mt-1.5 text-sm text-destructive">{errors.fps.message}</p>
              )}
            </div>
          </div>
        </div>

        {/* Video Settings */}
        <div className="panel-bg border border-border rounded-lg p-5">
          <div className="flex items-center gap-3 mb-4">
            <div className="h-8 w-1 bg-primary rounded-full" />
            <h2 className="text-lg font-medium text-foreground">
              {t('projects.form.resolution')}
            </h2>
          </div>

          <ProjectTemplatePicker
            selectedTemplateId={selectedTemplateId}
            onSelectTemplate={handleSelectTemplate}
            onSelectCustom={() => setSelectedTemplateId('custom')}
          />
          {selectedTemplateId === 'custom' && (
            <div className="mt-5 flex items-center gap-3">
              <div className="flex-1">
                <label
                  htmlFor="width"
                  className="block text-xs font-medium text-muted-foreground mb-1"
                >
                  {t('projects.form.widthPx')}
                </label>
                <input
                  id="width"
                  type="number"
                  {...register('width', { valueAsNumber: true })}
                  className="w-full px-3 py-2 bg-secondary border border-input rounded-md text-foreground placeholder:text-muted-foreground focus:outline-none focus:ring-2 focus:ring-ring focus:border-transparent transition-[color,border-color,box-shadow] duration-150"
                  placeholder="1920"
                  min={320}
                />
                {errors.width && (
                  <p className="mt-1 text-xs text-destructive">{errors.width.message}</p>
                )}
              </div>
              <span className="text-muted-foreground mt-4">×</span>
              <div className="flex-1">
                <label
                  htmlFor="height"
                  className="block text-xs font-medium text-muted-foreground mb-1"
                >
                  {t('projects.form.heightPx')}
                </label>
                <input
                  id="height"
                  type="number"
                  {...register('height', { valueAsNumber: true })}
                  className="w-full px-3 py-2 bg-secondary border border-input rounded-md text-foreground placeholder:text-muted-foreground focus:outline-none focus:ring-2 focus:ring-ring focus:border-transparent transition-[color,border-color,box-shadow] duration-150"
                  placeholder="1080"
                  min={240}
                />
                {errors.height && (
                  <p className="mt-1 text-xs text-destructive">{errors.height.message}</p>
                )}
              </div>
            </div>
          )}
        </div>
      </div>

      <div className="flex shrink-0 flex-wrap items-center justify-end gap-3 border-t border-border pt-4">
        {retime && (
          <label className="mr-auto flex min-w-0 flex-1 basis-72 items-center gap-2 text-sm" aria-live="polite">
            <input
              type="checkbox"
              className="size-4 shrink-0 accent-primary"
              checked={confirmed}
              required
              onChange={(event) => setConfirmed(event.target.checked)}
            />
            {t('projects.form.confirmRetime', {
              frames: retime.frames,
              before: retime.before.toLocaleString(i18n.language),
              after: retime.after.toLocaleString(i18n.language),
            })}
          </label>
        )}
        {onCancel ? (
          <Button
            type="button"
            variant="outline"
            size="lg"
            disabled={isSubmitting}
            onClick={onCancel}
          >
            {t('common.cancel')}
          </Button>
        ) : (
          <Button asChild variant="outline" size="lg">
            <Link to="/projects" disabled={isSubmitting}>{t('common.cancel')}</Link>
          </Button>
        )}
        <Button
          type="submit"
          size="lg"
          className="min-w-[160px]"
          disabled={!isValid || isSubmitting || needsConfirmation}
        >
          {isSubmitting
            ? t('common.saving')
            : project
              ? t('projects.form.updateProject')
              : t('projects.form.createProject')}
        </Button>
      </div>
    </form>
  )
}
