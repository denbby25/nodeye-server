import { toast } from 'sonner'

// The same Sonner system as the upstream sign-in form, used everywhere.
export const notify = {
  success: (message: string) => toast.success(message),
  error: (error: unknown) =>
    toast.error(
      error instanceof Error
        ? error.message
        : 'Something went wrong. Please try again.'
    ),
  promise: <T>(
    promise: Promise<T>,
    messages: {
      loading: string
      success?: string | ((value: T) => string)
      error?: string
    }
  ) => {
    toast.promise(promise, {
      ...messages,
      error:
        messages.error ??
        ((error: unknown) =>
          error instanceof Error
            ? error.message
            : 'Something went wrong. Please try again.'),
    })
    return promise
  },
}
